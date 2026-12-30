//! A key that an app set for its own server does not reach the server that a redirect names.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::mpsc::{channel, Receiver},
    thread,
};

use super::*;
use crate::http::{http_get_with_config, http_request_with_config, HttpRequestConfig};

/// A server that gives every request the answer `reply`. The second value gives the lines of each request it got.
fn server(reply: String) -> (String, Receiver<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let (seen, saw) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut lines = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                lines.push(line.trim_end().to_ascii_lowercase());
                line.clear();
            }
            if seen.send(lines).is_err() || stream.write_all(reply.as_bytes()).is_err() {
                return;
            }
        }
    });
    (base, saw)
}

fn sends_to(location: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

fn with_a_key() -> HttpRequestConfig {
    HttpRequestConfig::default()
        .with_timeout(20)
        .with_header("X-Api-Key", "1234")
        .with_header("Authorization", "Bearer 5678")
        .with_header("Accept", "text/plain")
}

fn has(lines: &[String], name: &str) -> bool {
    lines
        .iter()
        .any(|line| line.starts_with(&format!("{name}:")))
}

fn follow(url: &str, method: HttpMethod, to: To) -> Step {
    Step::Follow(Hop {
        url: String::from(url),
        method,
        to,
    })
}

#[test]
fn a_key_of_the_app_does_not_go_to_the_server_that_a_redirect_names() {
    let (stranger, at_the_stranger) = server(String::from(OK));
    let (own, at_the_own) = server(sends_to(&format!("{stranger}/there")));

    let answer = http_get_with_config(&format!("{own}/here"), &with_a_key()).expect("an answer");
    assert_eq!(answer.status_code, 200);
    assert_eq!(answer.final_url.as_str(), format!("{stranger}/there"));
    let passed: Vec<&str> = answer
        .redirect_history
        .as_ref()
        .iter()
        .map(azul_css::AzString::as_str)
        .collect();
    assert_eq!(passed, [format!("{own}/here"), format!("{stranger}/there")]);

    let first = at_the_own.recv().expect("the own server was asked");
    assert!(
        has(&first, "x-api-key") && has(&first, "authorization"),
        "{first:?}"
    );
    let second = at_the_stranger.recv().expect("the other server was asked");
    assert!(
        !has(&second, "x-api-key") && !has(&second, "authorization"),
        "{second:?}"
    );
    assert!(
        has(&second, "accept"),
        "what says nothing about the app goes along: {second:?}"
    );
}

#[test]
fn a_key_does_not_come_back_on_the_way_between_two_strangers() {
    // the second redirect stays on the stranger's server, which is not the app's
    let away = To::AnotherServer.and(To::SameServer);
    assert_eq!(away, To::AnotherServer);
    assert!(!away.takes(&HttpHeader::new("X-Api-Key", "1234")));
    assert!(To::SameServer.takes(&HttpHeader::new("X-Api-Key", "1234")));
    assert!(!To::SameServer.takes(&HttpHeader::new("Authorization", "Bearer 5678")));
    assert!(!To::SameServer.takes(&HttpHeader::new("Content-Type", "application/json")));
}

#[test]
fn a_server_that_sends_in_circles_is_left_after_ten_times() {
    let (base, asked) = server(sends_to("/again"));
    let answer = http_get_with_config(&base, &with_a_key());
    assert!(answer.is_err(), "{answer:?}");
    assert_eq!(asked.try_iter().count(), MOST_REDIRECTS + 1);
}

#[test]
fn a_redirect_from_https_to_http_or_to_a_file_is_refused() {
    for location in [
        "http://a.example/x",
        "file:///etc/passwd",
        "javascript:alert(1)",
    ] {
        let step = step(302, HttpMethod::Get, "https://a.example/", Some(location));
        assert!(matches!(step, Step::Refused(_)), "{location}: {step:?}");
    }
}

#[test]
fn the_same_server_is_the_same_host_and_port() {
    let get = |asked: &str, location: &str| step(301, HttpMethod::Get, asked, Some(location));
    assert_eq!(
        get("http://a.example/x", "https://A.example/x"),
        follow("https://a.example/x", HttpMethod::Get, To::SameServer)
    );
    assert_eq!(
        get("https://a.example/x/y", "../z"),
        follow("https://a.example/z", HttpMethod::Get, To::SameServer)
    );
    assert_eq!(
        get("https://a.example/", "//b.example/"),
        follow("https://b.example/", HttpMethod::Get, To::AnotherServer)
    );
    assert_eq!(
        get("https://a.example/", "https://a.example:444/"),
        follow("https://a.example:444/", HttpMethod::Get, To::AnotherServer)
    );
    assert_eq!(
        get("https://a.example/", "https://a.example@b.example/"),
        follow(
            "https://a.example@b.example/",
            HttpMethod::Get,
            To::AnotherServer
        )
    );
}

#[test]
fn a_request_with_a_body_is_not_sent_a_second_time() {
    let there = Some("/there");
    assert_eq!(
        step(307, HttpMethod::Post, "https://a.example/", there),
        Step::Answer
    );
    assert_eq!(
        step(308, HttpMethod::Delete, "https://a.example/", there),
        Step::Answer
    );
    assert_eq!(
        step(303, HttpMethod::Post, "https://a.example/", there),
        follow("https://a.example/there", HttpMethod::Get, To::SameServer)
    );
    assert_eq!(
        step(302, HttpMethod::Head, "https://a.example/", there),
        follow("https://a.example/there", HttpMethod::Head, To::SameServer)
    );
    assert_eq!(
        step(304, HttpMethod::Get, "https://a.example/", there),
        Step::Answer
    );
    assert_eq!(
        step(302, HttpMethod::Get, "https://a.example/", None),
        Step::Answer
    );

    let (base, asked) = server(String::from("HTTP/1.1 307 Temporary Redirect\r\nLocation: /there\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    let answer = http_request_with_config(
        HttpMethod::Post,
        &base,
        Some(b"x"),
        "text/plain",
        &with_a_key(),
    )
    .expect("an answer");
    assert_eq!(answer.status_code, 307);
    assert_eq!(asked.try_iter().count(), 1);
}

#[test]
fn an_error_shows_no_password_and_no_key_of_the_address() {
    assert_eq!(
        shown("https://me:secret@a.example/x?key=1234#there"),
        "https://a.example/x?..."
    );
    assert_eq!(shown("https://a.example/@me/x"), "https://a.example/@me/x");
    assert_eq!(shown("https://a.example#secret"), "https://a.example");
    assert_eq!(shown("a.example/x?key=1234"), "a.example/x?...");
    // nobody listens at port 1 of this computer
    let error = http_get_with_config(
        "http://me:secret@127.0.0.1:1/x?key=1234",
        &HttpRequestConfig::default().with_timeout(20),
    )
    .expect_err("no server");
    let text = error.to_string();
    assert!(!text.contains("secret") && !text.contains("1234"), "{text}");
}
