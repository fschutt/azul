#[cfg(feature = "debug-server")]
use std::io::{Read as _, Write as _};

use super::{answer_head, PAGE_POLICY};

/// What the browser is told for `name` in the policy, `None` when the policy does not name it.
fn sources(name: &str) -> Option<Vec<&'static str>> {
    PAGE_POLICY.trim().split(';').find_map(|part| {
        let mut words = part.split_whitespace();
        (words.next() == Some(name)).then(|| words.collect())
    })
}

/// A component of a stranger's project that is called `x'+fetch('/')+'`, or a test whose time is `<img src=x onerror=...>`: the browser runs
/// neither, because it runs the page's own files and nothing that stands in the page's text.
#[test]
fn the_browser_runs_no_script_that_stands_in_the_text_of_the_page() {
    assert_eq!(sources("script-src"), Some(vec!["'self'"]));
    // (these would let a script in by another way, or carry a file of the person away)
    assert_eq!(sources("default-src"), Some(vec!["'none'"]));
    assert_eq!(sources("connect-src"), Some(vec!["'self'"]));
    assert_eq!(sources("img-src"), Some(vec!["'self'", "data:"]));
    for closed in ["base-uri", "form-action", "frame-ancestors"] {
        assert_eq!(sources(closed), Some(vec!["'none'"]), "{closed}");
    }
    assert_eq!(PAGE_POLICY.trim().lines().count(), 1, "one line of the head");
}

/// The head of each answer carries the policy, and a body is never read as something that it does not say it is.
#[test]
fn every_answer_carries_the_policy() {
    let head = answer_head("200 OK", "text/html; charset=utf-8", "Content-Encoding: br\r\n", 7);
    assert!(head.starts_with("HTTP/1.0 200 OK\r\n"), "{head}");
    assert!(head.ends_with("\r\n\r\n"), "{head}");
    let policy = format!("Content-Security-Policy: {}", PAGE_POLICY.trim());
    for line in [policy.as_str(), "X-Content-Type-Options: nosniff", "Content-Encoding: br", "Content-Length: 7"] {
        assert!(head.split("\r\n").any(|there| there == line), "{line} is not in {head}");
    }
}

/// The page works under that policy: no element holds code, and each script is a file.
#[test]
fn no_element_of_the_page_holds_code() {
    let page = include_str!("../debugger/debugger.html");
    let script = include_str!("../debugger/debugger.js");
    for (name, text) in [("debugger.html", page), ("debugger.js", script)] {
        for event in ["click", "change", "input", "keydown", "focus", "blur", "dragstart", "error", "load"] {
            for quote in ['"', '\'', '\\'] {
                let code = format!(" on{event}={quote}");
                assert!(!text.contains(&code), "{name} has{code}");
            }
        }
    }
    let scripts = page.matches("<script").count();
    assert!(scripts > 0 && page.matches("<script src=\"./").count() == scripts, "a script in the text of the page");
}

/// The answer of the real server code to `head`, over a real socket.
#[cfg(feature = "debug-server")]
fn answer_to(guard: &super::Guard, head: &str) -> String {
    let (requests, _taken) = spmc::channel::<super::DebugRequest>();
    let requests = std::sync::Arc::new(std::sync::Mutex::new(requests));
    let startup = crate::desktop::startup_timeline::StartupTimeline::disabled();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
    let to = listener.local_addr().expect("bound");
    std::thread::scope(|scope| {
        let asking = scope.spawn(move || {
            let mut stream = std::net::TcpStream::connect(to).expect("the server listens");
            stream.write_all(head.as_bytes()).expect("sent");
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).expect("answered");
            String::from_utf8_lossy(&answer).into_owned()
        });
        let (mut stream, _) = listener.accept().expect("a connection");
        super::handle_http_connection(&mut stream, &requests, &startup, guard);
        asking.join().expect("no panic")
    })
}

#[cfg(feature = "debug-server")]
fn guard_with_a_key() -> super::Guard {
    super::Guard::new(41000, super::Secret::from_random([0xab; 16]), super::Secret::from_random([0xcd; 16]), std::sync::Arc::default(), super::Opener::App)
}

/// The page and the answer to somebody without the key come with the policy.
#[cfg(feature = "debug-server")]
#[test]
fn the_page_and_a_refusal_come_with_the_policy() {
    let guard = guard_with_a_key();
    let key = format!("X-Azul-Key: {}\r\n", "ab".repeat(16));
    for (key, status) in [(key.as_str(), "HTTP/1.0 200 OK"), ("", "HTTP/1.0 403 Forbidden")] {
        let answer = answer_to(&guard, &format!("GET / HTTP/1.0\r\nHost: 127.0.0.1:41000\r\n{key}\r\n"));
        assert!(answer.starts_with(status), "{answer:.200}");
        assert!(answer.contains(&format!("\r\nContent-Security-Policy: {}\r\n", PAGE_POLICY.trim())), "{answer:.600}");
    }
}

/// The browser gets the key as its cookie, once. Whoever reads the address in the list of programs gets a page and no key.
#[cfg(feature = "debug-server")]
#[test]
fn the_second_visit_with_a_link_gets_a_page_and_no_key() {
    let guard = guard_with_a_key();
    let address = guard.links.address(41000, super::Secret::from_random([7; 16]), std::time::Instant::now());
    let target = address.strip_prefix("http://127.0.0.1:41000").expect("this server");
    let head = format!("GET {target} HTTP/1.0\r\nHost: 127.0.0.1:41000\r\n\r\n");
    let first = answer_to(&guard, &head);
    let folder = format!("/{}/", "cd".repeat(16));
    assert!(first.starts_with(&format!("HTTP/1.0 302 Found\r\nLocation: {folder}\r\n")), "{first}");
    assert!(first.contains(&format!("\r\nSet-Cookie: azul_key_41000={}; Path={folder};", "ab".repeat(16))), "{first}");
    // the browser goes on to the page, and the page loads its files from the same folder
    for (file, kind) in [("", "text/html"), ("debugger.js", "application/javascript"), ("debugger.css", "text/css")] {
        let cookie = format!("Cookie: azul_key_41000={}", "ab".repeat(16));
        let answer = answer_to(&guard, &format!("GET {folder}{file} HTTP/1.0\r\nHost: 127.0.0.1:41000\r\n{cookie}\r\n\r\n"));
        assert!(answer.starts_with(&format!("HTTP/1.0 200 OK\r\nContent-Type: {kind}")), "{file}: {answer:.200}");
    }
    let second = answer_to(&guard, &head);
    assert!(second.starts_with("HTTP/1.0 403 Forbidden\r\n"), "{second}");
    assert!(second.contains("This link does not work any more"), "{second}");
    assert!(!second.contains(&"ab".repeat(16)), "{second}");
}

/// A script whose variable is empty believes in a key that is none: it is told so, and no server listens.
#[cfg(feature = "debug-server")]
#[test]
fn a_server_does_not_start_with_a_key_that_is_none() {
    let startup = std::sync::Arc::new(crate::desktop::startup_timeline::StartupTimeline::disabled());
    let started = super::start_debug_server_checked(0, &super::DebugKey::Unusable, super::Opener::Terminal, startup);
    let why = started.err().expect("not started");
    assert!(why.contains(super::DEBUG_KEY_VAR), "{why}");
    assert!(matches!(super::debug_server_address(), azul_css::OptionString::None), "and nobody gets a link to it");
}

/// A callback of the app starts the server: it takes the key of the app's start, and an unusable one refuses there too instead of being passed
/// over for a key that the script does not know. A running app does not end over it: the answer is an error.
#[cfg(feature = "debug-server")]
#[test]
fn a_server_that_a_callback_starts_takes_the_key_of_the_apps_start() {
    let mut settings = crate::desktop::app_settings::AppSettings::default();
    settings.layout.e2e.debug_key = super::DebugKey::Unusable;
    let app = crate::desktop::shell2::common::app_shared::AppShared::with_settings(&azul_core::resources::AppConfig::default(), settings);
    let why = super::start_by_the_app(0, &app).err().expect("not started");
    assert!(why.contains(super::DEBUG_KEY_VAR), "{why}");
}
