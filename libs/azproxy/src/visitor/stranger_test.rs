use std::{io::{Read, Write}, net::TcpListener};

use azul_storage::testing::TempDir;
use serde_json::json;

use super::*;

const SITE: &str = "site.example.org";

fn settings(value: &serde_json::Value) -> Settings {
    Settings::from_json(value, None).unwrap()
}

fn asked(path: &str, wants: Wants, gets: Gets) -> Asked {
    Asked { path: path.to_string(), wants, gets }
}

#[test]
fn a_path_of_each_rule_is_asked_for_and_the_front_page_always() {
    let all = |settings: Option<&Settings>, rule: Option<&Rule>| paths(settings, rule).into_iter().map(|(path, wants)| format!("{path}{}", if wants == Wants::SignIn { " closed" } else { "" })).collect::<Vec<_>>();
    assert_eq!(all(None, None), ["/"]);
    assert_eq!(all(Some(&settings(&json!({"mode": "anonymous", "require": ["/a/*"]}))), None), ["/"]);
    assert_eq!(all(Some(&settings(&json!({"mode": "passkeys"}))), None), ["/ closed"], "a mode without a path is for the whole site");
    let some = settings(&json!({"mode": "passkeys", "require": ["/kasse/*", "*.pdf", "/year/:n/list", "/_azl/sql", "/kasse/*"]}));
    assert_eq!(all(Some(&some), None), ["/", "/kasse/ closed", "/x.pdf closed", "/year/x/list closed"]);
    let rule = Rule { mode: Mode::Passkeys, require: vec!["/kasse/*".to_string(), "/more".to_string()] };
    assert_eq!(all(Some(&some), Some(&rule)).last().map(String::as_str), Some("/more closed"));
    assert_eq!(all(None, Some(&rule)), ["/", "/kasse/ closed", "/more closed"], "the version says it, and nobody made settings");
}

#[test]
fn only_the_sign_in_and_the_closed_site_hold_a_visitor_up() {
    assert_eq!(Gets::of(401, "HTTP/1.1 401 Unauthorized\r\n\r\n{\"error\":\"sign-in\"}"), Gets::SignIn);
    assert_eq!(Gets::of(503, &format!("HTTP/1.1 503 x\r\n\r\n{CLOSED}")), Gets::Closed);
    // An app that has a sign-in of its own, one that does not start, and a page that is not there: the request came through.
    for (status, text) in [(401, "WWW-Authenticate: Basic"), (503, "is starting"), (404, ""), (200, ""), (303, "")] {
        let one = asked("/kasse/", Wants::SignIn, Gets::of(status, text));
        assert!(one.is_open() && one.words().ends_with("although it asks for a sign-in"), "{one:?}");
        assert!(!asked("/", Wants::Nothing, Gets::of(status, text)).is_open());
    }
    for (status, text) in [(429, ""), (503, "HTTP/1.1 503 x\r\nAzl-Paused: 1\r\n\r\nBack soon")] {
        let one = asked("/kasse/", Wants::SignIn, Gets::of(status, text));
        assert!(one.gets == Gets::Unsaid(status) && !one.is_open() && one.words().contains("not known"), "{one:?}");
    }
    assert_eq!(Gets::of(503, "HTTP/1.1 503 x\r\n\r\nAzl-Paused: 1"), Gets::Site(503), "a page may write what it likes");
}

#[test]
fn the_line_of_a_server_is_read_again() {
    for one in [asked("/", Wants::Nothing, Gets::Site(200)), asked("/a b/", Wants::SignIn, Gets::SignIn), asked("/x", Wants::SignIn, Gets::Closed), asked("/x", Wants::SignIn, Gets::Site(404)), asked("/x", Wants::SignIn, Gets::Unsaid(429))] {
        assert_eq!(Asked::read(&one.line()), Some(one));
    }
    for bad in ["", "sign-in", "sign-in site x /", "maybe site 200 /", "sign-in gone 200 /", "sign-in site 200 x"] {
        assert_eq!(Asked::read(bad), None, "{bad}");
    }
}

#[test]
fn the_server_that_runs_is_asked_and_nothing_is_said_of_one_that_does_not() {
    let dir = TempDir::new("azproxy-stranger");
    let store = Store::new(dir.path().join("proxy"));
    store.ensure_site(SITE).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = [0u8; 200];
        let read = stream.read(&mut head).unwrap();
        stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nhello").unwrap();
        String::from_utf8_lossy(&head[..read]).to_string()
    });
    assert_eq!(ask(&store, SITE, at, 1).unwrap(), [asked("/", Wants::Nothing, Gets::Site(200))]);
    let head = server.join().unwrap();
    assert!(head.starts_with("GET / ") && head.contains(&format!("Host: {SITE}\r\n")), "{head}");
    assert_eq!(ask(&store, SITE, at, 1).unwrap_err().code, "no-answer");
}
