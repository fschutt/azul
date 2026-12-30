use std::{sync::Arc, time::Instant};

use azul_layout::e2e::links::{Links, Secret, LINK_LIFE};

use super::{Access, Caller, Guard, Opener, OPEN_AGAIN, REFUSED_ACCOUNT, REFUSED_HOST, REFUSED_KEY, REFUSED_NOT_READ, REFUSED_ORIGIN, START_AGAIN};

const KEY: &str = "0123456789abcdef0123456789abcdef";
/// The name of the folder of this run.
const PLACE: &str = "fedcba9876543210fedcba9876543210";

fn guard(opener: Opener) -> Guard {
    Guard::new(41000, Secret::parse(KEY).expect("a key"), Secret::parse(PLACE).expect("a name"), Arc::new(Links::default()), opener)
}

fn guarded() -> Guard {
    guard(Opener::App)
}

/// What the server does with a request that comes now.
fn judge(guard: &Guard, method: &str, target: &str, request: &str) -> Access {
    guard.judge(method, target, request, &|| Caller::OwnAccount, Instant::now())
}

/// The answer to a link that works: the cookie, and `path` in the folder of this run.
fn enter(path: &str) -> Access {
    Access::Enter { to: format!("/{PLACE}{path}") }
}

/// The `Cookie` line that a browser with the cookie of `guard` sends with a request for `path` on any port of 127.0.0.1. A browser compares
/// the path and never the port (RFC 6265, 5.1.4 and 8.5).
fn cookie_line(guard: &Guard, path: &str) -> Option<String> {
    let line = guard.set_cookie();
    let mut parts = line.split("; ");
    let pair = parts.next().expect("the pair");
    let folder = parts.find_map(|part| part.strip_prefix("Path=")).expect("a path");
    assert!(folder.ends_with('/'), "{folder}");
    path.starts_with(folder).then(|| format!("Cookie: {pair}"))
}

/// The target of a new link of this server: `/?enter=<word>`, the word made of `byte`.
fn link(guard: &Guard, byte: u8) -> String {
    let address = guard.links.address(guard.port, Secret::from_random([byte; 16]), Instant::now());
    assert!(!address.contains(KEY) && !address.contains(PLACE), "an address stands in the list of programs: {address}");
    address.strip_prefix("http://127.0.0.1:41000").expect("this server").to_string()
}

/// A browser asks for `target`, with these header lines.
fn visit(guard: &Guard, target: &str, headers: &[&str]) -> Access {
    let headers = [&["Host: 127.0.0.1:41000"][..], headers].concat();
    judge(guard, "GET", target, &request(&format!("GET {target} HTTP/1.1"), &headers, ""))
}

/// A request text: the first line and the headers, then an empty line and a body.
fn request(first: &str, headers: &[&str], body: &str) -> String {
    format!("{first}\r\n{}\r\n\r\n{body}", headers.join("\r\n"))
}

#[test]
fn whoever_holds_the_key_is_answered_under_every_name_of_this_computer() {
    let guard = guarded();
    let key = format!("X-Azul-Key: {KEY}");
    for host in ["127.0.0.1:41000", "localhost:41000", "[::1]:41000", "0.0.0.0:41000", "Localhost", "app.localhost:1"] {
        let text = request("GET /health HTTP/1.1", &[&format!("Host: {host}"), &key], "");
        assert_eq!(judge(&guard, "GET", "/health", &text), Access::Open, "{host}");
    }
    // a client of HTTP/1.0 sends no Host at all
    assert_eq!(judge(&guard, "GET", "/health", &request("GET /health HTTP/1.0", &[&key], "")), Access::Open);
}

/// Another account of this computer finds the port of an app that a developer started with `AZ_DEBUG=8765` and asks it for a file. The server
/// of every opener asks for the key, so there is none that answers.
#[test]
fn another_account_that_finds_the_port_is_refused() {
    for opener in [Opener::App, Opener::Terminal] {
        let guard = guard(opener);
        for (method, target) in [("GET", "/"), ("GET", "/health"), ("GET", "/startup"), ("POST", "/"), ("POST", "/?key=")] {
            let text = request(&format!("{method} {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], r#"{"op":"read_file","path":"/etc/passwd"}"#);
            assert_eq!(judge(&guard, method, target, &text), Access::Refuse(REFUSED_KEY), "{opener:?} {method} {target}");
        }
        let guess = request("POST / HTTP/1.0", &["X-Azul-Key: 00000000000000000000000000000000"], "{}");
        assert_eq!(judge(&guard, "POST", "/", &guess), Access::Refuse(REFUSED_KEY), "{opener:?}");
    }
}

#[test]
fn a_name_on_the_internet_is_refused_whatever_its_port() {
    for guard in [guard(Opener::Terminal), guarded()] {
        for host in ["evil.example:8765", "127.0.0.1.evil.example", "localhost.evil.example:41000", "example.com"] {
            let text = request("POST / HTTP/1.1", &[&format!("Host: {host}"), &format!("X-Azul-Key: {KEY}")], "{}");
            assert_eq!(judge(&guard, "POST", "/", &text), Access::Refuse(REFUSED_HOST), "{host}");
        }
    }
}

#[test]
fn a_header_in_the_body_is_not_a_header() {
    let key = format!("X-Azul-Key: {KEY}");
    let text = request("POST / HTTP/1.1", &["Host: 127.0.0.1:41000", &key], "Host: evil.example\r\nOrigin: http://evil.example");
    assert_eq!(judge(&guarded(), "POST", "/", &text), Access::Open);
    let text = request("POST / HTTP/1.1", &["Host: 127.0.0.1:41000"], &key);
    assert_eq!(judge(&guarded(), "POST", "/", &text), Access::Refuse(REFUSED_KEY));
}

#[test]
fn a_page_of_another_site_cannot_post_to_the_server() {
    for guard in [guard(Opener::Terminal), guarded()] {
        let text = request(
            "POST / HTTP/1.1",
            &["Host: 127.0.0.1:41000", "Origin: https://evil.example", &format!("Cookie: azul_key_41000={KEY}")],
            "{}",
        );
        assert_eq!(judge(&guard, "POST", "/", &text), Access::Refuse(REFUSED_ORIGIN));
        // an origin of nothing (a sandboxed frame, a data: page) is no origin at all
        let text = request("POST / HTTP/1.1", &["Host: 127.0.0.1:41000", "Origin: null"], "{}");
        assert_eq!(judge(&guard, "POST", "/", &text), Access::Refuse(REFUSED_ORIGIN));
    }
}

#[test]
fn a_page_on_another_local_port_is_refused() {
    // (the browser sends the cookie along: its jar is one for all ports of 127.0.0.1)
    let cookie = format!("Cookie: azul_key_41000={KEY}");
    for origin in ["http://localhost:3000", "http://127.0.0.1:3000", "http://127.0.0.1"] {
        let text = request("POST / HTTP/1.1", &["Host: 127.0.0.1:41000", &format!("Origin: {origin}"), &cookie], "{}");
        assert_eq!(judge(&guarded(), "POST", "/", &text), Access::Refuse(REFUSED_ORIGIN), "{origin}");
        let no_host = request("POST / HTTP/1.0", &[&format!("Origin: {origin}"), &cookie], "{}");
        assert_eq!(judge(&guarded(), "POST", "/", &no_host), Access::Refuse(REFUSED_ORIGIN), "{origin}");
    }
}

#[test]
fn the_page_the_server_served_may_post_with_the_cookie_it_was_given() {
    // the last one: the server of a phone, which `adb forward tcp:9000 tcp:41000` brings to this computer
    for host in ["127.0.0.1:41000", "localhost:41000", "[::1]:41000", "127.0.0.1:9000"] {
        let text = request(
            "POST / HTTP/1.1",
            &[&format!("Host: {host}"), &format!("Origin: http://{host}"), &format!("Cookie: theme=dark; azul_key_41000={KEY}; a=b")],
            "{}",
        );
        assert_eq!(judge(&guarded(), "POST", "/", &text), Access::Open, "{host}");
    }
}

#[test]
fn a_request_without_the_key_or_with_another_is_refused() {
    let guard = guarded();
    let bare = request("GET /health HTTP/1.1", &["Host: 127.0.0.1:41000"], "");
    assert_eq!(judge(&guard, "GET", "/health", &bare), Access::Refuse(REFUSED_KEY));
    let wrong = request("GET /health HTTP/1.1", &["Host: 127.0.0.1:41000", "Cookie: azul_key_41000=ffff"], "");
    assert_eq!(judge(&guard, "GET", "/health", &wrong), Access::Refuse(REFUSED_KEY));
    // the key of another editor on this machine (another port) is no key of this one
    let other = request("GET /health HTTP/1.1", &["Host: 127.0.0.1:41000", &format!("Cookie: azul_key_41001={KEY}")], "");
    assert_eq!(judge(&guard, "GET", "/health", &other), Access::Refuse(REFUSED_KEY));
    // a key that is a prefix of the real one
    let short = request("GET /health HTTP/1.1", &["Host: 127.0.0.1:41000", "X-Azul-Key: 0123"], "");
    assert_eq!(judge(&guard, "GET", "/health", &short), Access::Refuse(REFUSED_KEY));
    // the key itself in an address, where the list of programs and the history would show it
    assert_eq!(visit(&guard, &format!("/?key={KEY}"), &[]), Access::Refuse(REFUSED_KEY));
    assert_eq!(visit(&guard, &format!("/?enter={KEY}"), &[]), Access::OpenAgain(OPEN_AGAIN));
}

#[test]
fn a_script_sends_the_key_as_a_header() {
    let text = request("POST / HTTP/1.1", &["Host: 127.0.0.1:41000", &format!("x-azul-key: {KEY}")], "{}");
    assert_eq!(judge(&guarded(), "POST", "/", &text), Access::Open);
}

/// The opener's arguments stand in the list of programs: another account reads the link there and asks for the same address.
#[test]
fn a_link_read_in_the_list_of_programs_lets_nobody_in_after_the_browser() {
    let guard = guarded();
    let target = link(&guard, 7);
    assert_eq!(visit(&guard, &target, &[]), enter("/"), "the browser of the person");
    assert_eq!(visit(&guard, &target, &[]), Access::OpenAgain(OPEN_AGAIN), "the other account");
}

/// The line of a terminal is read a minute later.
#[test]
fn a_link_that_is_a_minute_old_lets_nobody_in() {
    let guard = guarded();
    let target = link(&guard, 7);
    let text = request(&format!("GET {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], "");
    assert_eq!(guard.judge("GET", &target, &text, &|| Caller::OwnAccount, Instant::now() + LINK_LIFE), Access::OpenAgain(OPEN_AGAIN));
}

/// Where a new link comes from: the next start of the app, which is AzBuilder or the program of a developer.
#[test]
fn a_used_link_says_where_a_new_one_comes_from() {
    for (opener, page) in [(Opener::App, OPEN_AGAIN), (Opener::Terminal, START_AGAIN)] {
        let guard = guard(opener);
        assert_eq!(visit(&guard, &format!("/?enter={}", "7".repeat(32)), &[]), Access::OpenAgain(page), "{opener:?}");
    }
}

#[test]
fn a_link_is_answered_with_the_same_address_without_its_word() {
    let guard = guarded();
    let word = link(&guard, 7).split_off("/?".len());
    assert_eq!(visit(&guard, &format!("/debugger.js?a=1&{word}&b=2"), &[]), enter("/debugger.js?a=1&b=2"));
    // only a GET trades the word for the cookie: a POST must already hold it, and spends nothing
    let target = link(&guard, 8);
    let text = request(&format!("POST {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], "{}");
    assert_eq!(judge(&guard, "POST", &target, &text), Access::Refuse(REFUSED_KEY));
    assert_eq!(visit(&guard, &target, &[]), enter("/"));
}

/// The link stands in the list of programs before the browser has asked. A program of another account that watches the list asks first.
#[test]
fn a_program_of_another_account_that_is_faster_than_the_browser_gets_nothing() {
    let guard = guarded();
    let target = link(&guard, 7);
    let text = request(&format!("GET {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], "");
    let ask = |who: Caller| guard.judge("GET", &target, &text, &|| who, Instant::now());
    assert_eq!(ask(Caller::OtherAccount), Access::Refuse(REFUSED_ACCOUNT));
    assert_eq!(ask(Caller::OwnAccount), enter("/"), "and the link still works for the browser");
}

/// The system could not be asked: nobody comes in, and the link still works when the person loads the page again.
#[test]
fn a_link_waits_while_the_account_cannot_be_read() {
    let guard = guarded();
    let target = link(&guard, 7);
    let text = request(&format!("GET {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], "");
    let ask = |who: Caller| guard.judge("GET", &target, &text, &|| who, Instant::now());
    assert_eq!(ask(Caller::NotRead), Access::Refuse(REFUSED_NOT_READ));
    assert_eq!(ask(Caller::OwnAccount), enter("/"));
}

/// A system that does not say who asks: the word alone decides.
#[test]
fn a_link_works_where_the_system_does_not_tell_the_account() {
    let guard = guarded();
    let target = link(&guard, 7);
    let text = request(&format!("GET {target} HTTP/1.1"), &["Host: 127.0.0.1:41000"], "");
    assert_eq!(guard.judge("GET", &target, &text, &|| Caller::NotTold, Instant::now()), enter("/"));
}

/// A page on the internet that knows a link (a name of its own that points at this computer): refused, and the link is not spent.
#[test]
fn a_rebound_name_does_not_spend_a_link() {
    let guard = guarded();
    let target = link(&guard, 7);
    let text = request(&format!("GET {target} HTTP/1.1"), &["Host: evil.example:41000"], "");
    assert_eq!(judge(&guard, "GET", &target, &text), Access::Refuse(REFUSED_HOST));
    assert_eq!(visit(&guard, &target, &[]), enter("/"));
}

#[test]
fn the_cookie_is_for_this_port_only_and_cannot_be_read_by_a_script() {
    assert_eq!(guarded().cookie_name(), "azul_key_41000");
    assert_eq!(guarded().set_cookie(), format!("azul_key_41000={KEY}; Path=/{PLACE}/; Max-Age=86400; HttpOnly; SameSite=Strict"));
}

/// A browser sends a cookie to every port of 127.0.0.1. Another account of the computer has a page on a port of its own, and the person opens
/// it in the browser that also has the editor open.
#[test]
fn a_server_on_another_port_does_not_get_the_key() {
    let guard = guarded();
    for asked in ["/", "/index.html", "/debugger.js", "/fedcba98/", "/00000000000000000000000000000000/"] {
        assert_eq!(cookie_line(&guard, asked), None, "{asked}");
    }
    let page = guard.folder();
    for asked in [page.clone(), format!("{page}debugger.js")] {
        let cookie = cookie_line(&guard, &asked).expect("the page of this server gets it");
        assert_eq!(visit(&guard, &asked, &[&cookie]), Access::Open, "{asked}");
    }
}

#[test]
fn the_folder_of_the_run_is_taken_off_the_address() {
    let guard = guarded();
    assert_eq!(guard.inside(&format!("/{PLACE}/")), "/");
    assert_eq!(guard.inside(&format!("/{PLACE}/debug/compile?lang=c")), "/debug/compile?lang=c");
    for other in ["/", "/health", "/fedcba98/x", ""] {
        assert_eq!(guard.inside(other), other);
    }
    // (no address inside the folder, and none that leads to another server)
    let longer = format!("/{PLACE}0/");
    assert_eq!(guard.inside(&longer), longer);
    let bare = format!("/{PLACE}");
    assert_eq!(guard.inside(&bare), bare);
}

/// The person closes the whole browser and opens the editor again from its history. A cookie without a time of its own ends with the
/// browser, and the design in the window had no editor any more.
#[test]
fn a_browser_that_was_closed_is_let_in_again() {
    let guard = guarded();
    let line = guard.set_cookie();
    assert!(line.split("; ").any(|part| part.starts_with("Max-Age=")), "{line}");
    let page = guard.folder();
    let cookie = cookie_line(&guard, &page).expect("the address in the history is in the folder");
    assert_eq!(visit(&guard, &page, &[&cookie]), Access::Open);
}

#[test]
fn only_the_word_is_taken_off_the_address() {
    assert_eq!(super::without_word("/"), "/");
    assert_eq!(super::without_word("/?enter=abc"), "/");
    assert_eq!(super::without_word("/p?enter=abc&x=1"), "/p?x=1");
    assert_eq!(super::without_word("/p?x=1&entered=2&enter=abc"), "/p?x=1&entered=2");
}

#[test]
fn the_host_of_an_authority_is_what_stands_before_its_port() {
    assert_eq!(super::host_of("127.0.0.1:8765"), "127.0.0.1");
    assert_eq!(super::host_of("localhost"), "localhost");
    assert_eq!(super::host_of("[::1]:8765"), "::1");
}

#[test]
fn the_redirect_never_leaves_this_server() {
    let guard = guarded();
    let word = link(&guard, 7).split_off("/?".len());
    for target in [
        format!("//evil.example/?{word}"),
        format!("/\\evil.example/?{word}"),
        format!("http://evil.example/?{word}"),
        format!("/{PLACE}//evil.example/?{word}"),
    ] {
        assert_eq!(visit(&guard, &target, &[]), Access::Refuse(REFUSED_KEY), "{target}");
    }
}
