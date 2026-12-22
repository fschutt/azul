//! L17: a website the developer visits cannot press a button of the sandbox. Each request goes over a real socket, as a
//! browser writes it, and what counts is what the sandbox did, not only what it answered.

use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::Value;

use crate::{guard::from_another_site, server::start_as, Config, Running};

fn sandbox() -> (Running, String) {
    let running = start_as(Config { port: 0, ..Config::default() }, true).expect("a sandbox on a free port");
    let host = running.base_url().trim_start_matches("http://").to_string();
    (running, host)
}

/// One request as it is on the wire; the status and the body.
fn send(host: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut text = format!("{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|(name, _)| *name == "Host") {
        text.push_str(&format!("Host: {host}\r\n"));
    }
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("\r\n");
    text.push_str(body);
    let mut stream = TcpStream::connect(host).unwrap();
    stream.write_all(text.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default();
    (status, body)
}

const DECLINE: &str = r#"{"name":"decline_next"}"#;

fn declines(host: &str) -> bool {
    let (_, state) = send(host, "GET", "/_dev/state", &[], "");
    let state: Value = serde_json::from_str(&state).unwrap();
    state["switches"]["decline_next"].as_bool().unwrap()
}

/// What browsers send for a page of `https://shop.example`, of another port of this computer, and of nobody.
#[test]
fn a_page_of_another_site_presses_nothing() {
    let (running, host) = sandbox();
    let ours = format!("http://{host}");
    let port = host.rsplit(':').next().unwrap().to_string();
    let other_port = ("Origin", "http://127.0.0.1:3000");
    let requests: Vec<(&str, Vec<(&str, &str)>)> = vec![
        // The finding: <form enctype=text/plain> posts JSON without asking first.
        ("a text/plain form", vec![("Origin", "https://shop.example"), ("Content-Type", "text/plain"), ("Sec-Fetch-Site", "cross-site")]),
        ("the same from an older browser", vec![("Origin", "https://shop.example"), ("Content-Type", "text/plain")]),
        ("a no-cors fetch", vec![("Origin", "https://shop.example"), ("Content-Type", "application/x-www-form-urlencoded"), ("Sec-Fetch-Site", "cross-site"), ("Sec-Fetch-Mode", "no-cors")]),
        ("a page that hides its referrer", vec![("Origin", "null"), ("Content-Type", "application/json")]),
        ("a sandboxed frame", vec![("Origin", "null"), ("Sec-Fetch-Site", "cross-site"), ("Content-Type", "text/plain")]),
        ("another port of this computer", vec![other_port, ("Sec-Fetch-Site", "same-site"), ("Content-Type", "application/json")]),
        ("another port, older browser", vec![other_port, ("Content-Type", "application/json")]),
        ("an origin that only starts like ours", vec![("Origin", "http://127.0.0.1:87849"), ("Content-Type", "application/json")]),
        ("two origins", vec![("Origin", ours.as_str()), ("Origin", "https://shop.example")]),
        ("no origin and the body of a form", vec![("Content-Type", "text/plain")]),
        ("a file form", vec![("Content-Type", "multipart/form-data; boundary=x")]),
    ];
    for (what, headers) in &requests {
        let (status, _) = send(&host, "POST", "/_dev/switch", headers, DECLINE);
        assert_eq!(status, 403, "{what}");
        assert!(!declines(&host), "{what}: the switch is as it was");
    }
    // A name that resolves to this computer (DNS rebinding) names itself in the Host and is same-origin for its page.
    let rebound = format!("shop.example:{port}");
    let origin = format!("http://{rebound}");
    let headers = [("Host", rebound.as_str()), ("Origin", origin.as_str()), ("Sec-Fetch-Site", "same-origin")];
    assert_eq!(send(&host, "POST", "/_dev/switch", &headers, DECLINE).0, 403);
    assert!(!declines(&host));
    // The credits' pages, and a provider's.
    let cross = [("Origin", "https://shop.example"), ("Content-Type", "application/x-www-form-urlencoded")];
    for path in ["/credits/pay/tu_1", "/credits/_dev/owner", "/stripe/pay/cs_1", "/gocardless/flow/x", "/credits/v1/credits/topup"] {
        assert_eq!(send(&host, "POST", path, &cross, "x=1").0, 403, "{path}");
    }
    // A message to the bridge that a picture of another site would send.
    assert_eq!(send(&host, "GET", "/_bridge/paid", &[("Sec-Fetch-Site", "cross-site")], "").0, 403);
    let (_, state) = send(&host, "GET", "/_dev/state", &[], "");
    assert!(!state.contains("paid"), "{state}");
    running.stop();
}

/// Our own pages, the app's backend, curl and the tests go on: none of them is a browser on another site.
#[test]
fn our_own_pages_and_programs_of_this_computer_go_on() {
    let (running, host) = sandbox();
    let ours = format!("http://{host}");
    let json = ("Content-Type", "application/json");
    for (what, headers) in [
        ("our page", vec![("Origin", ours.as_str()), ("Sec-Fetch-Site", "same-origin"), json]),
        ("our page in an older browser", vec![("Origin", ours.as_str()), json]),
        ("our page, its referrer hidden", vec![("Origin", "null"), ("Sec-Fetch-Site", "same-origin"), json]),
        ("curl with JSON", vec![json]),
        ("curl -d", vec![("Content-Type", "application/x-www-form-urlencoded")]),
        ("a program without a kind", vec![]),
    ] {
        assert_eq!(send(&host, "POST", "/_dev/switch", &headers, DECLINE).0, 200, "{what}");
        assert!(declines(&host), "{what}");
        assert_eq!(send(&host, "POST", "/_dev/reset", &[], "").0, 200);
        assert!(!declines(&host));
    }
    assert_eq!(send(&host, "GET", "/_bridge/ready", &[("Sec-Fetch-Site", "same-origin")], "").0, 204);
    assert_eq!(send(&host, "GET", "/", &[("Sec-Fetch-Site", "cross-site")], "").0, 200, "a link shows a page");
    running.stop();
}

#[test]
fn the_method_and_the_headers_are_read_in_any_case() {
    let headers = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
    };
    let cross = headers(&[("host", "127.0.0.1:1"), ("ORIGIN", "https://shop.example")]);
    for method in ["POST", "post", "PUT", "DELETE", "PATCH", "OPTIONS", ""] {
        assert!(from_another_site(method, "/_dev/reset", &cross).is_some(), "{method}");
    }
    for method in ["GET", "get", "HEAD"] {
        assert!(from_another_site(method, "/_dev/state", &cross).is_none(), "{method}");
    }
    let shouting = headers(&[("Host", "LOCALHOST:8784"), ("Origin", "http://localhost:8784")]);
    assert!(from_another_site("POST", "/", &shouting).is_none());
}
