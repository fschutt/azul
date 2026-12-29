#[cfg(feature = "debug-server")]
use std::io::{Read, Write};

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

/// One connection to the real server code, over a real socket: the page and the answer to somebody without the key come with the policy.
#[cfg(feature = "debug-server")]
#[test]
fn the_page_and_a_refusal_come_with_the_policy() {
    let (requests, _taken) = spmc::channel::<super::DebugRequest>();
    let requests = std::sync::Arc::new(std::sync::Mutex::new(requests));
    let startup = crate::desktop::startup_timeline::StartupTimeline::disabled();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
    let port = listener.local_addr().expect("bound").port();
    let guard = super::Guard::new(port, Some("abcdef".to_string()));
    for (key, status) in [("X-Azul-Key: abcdef\r\n", "HTTP/1.0 200 OK"), ("", "HTTP/1.0 403 Forbidden")] {
        let answer = std::thread::scope(|scope| {
            let asking = scope.spawn(move || {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("the server listens");
                write!(stream, "GET / HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n{key}\r\n").expect("sent");
                let mut answer = Vec::new();
                stream.read_to_end(&mut answer).expect("answered");
                String::from_utf8_lossy(&answer).into_owned()
            });
            let (mut stream, _) = listener.accept().expect("a connection");
            super::handle_http_connection(&mut stream, &requests, &startup, &guard);
            asking.join().expect("no panic")
        });
        assert!(answer.starts_with(status), "{answer:.200}");
        assert!(answer.contains(&format!("\r\nContent-Security-Policy: {}\r\n", PAGE_POLICY.trim())), "{answer:.600}");
    }
}
