use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use super::*;
use crate::HttpReply;

const PAGE: &str = "https://drive.example.test";

/// Answers what it was given, and keeps what it was asked.
#[derive(Clone, Default)]
struct Script {
    replies: Arc<Mutex<VecDeque<HttpReply>>>,
    asked: Arc<Mutex<Vec<HttpCall>>>,
}

impl Script {
    fn new(replies: Vec<HttpReply>) -> Script {
        Script { replies: Arc::new(Mutex::new(replies.into())), ..Script::default() }
    }
}

impl Transport for Script {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.clone());
        self.replies.lock().unwrap().pop_front().ok_or_else(|| String::from("nobody answers"))
    }
}

fn reply(status: u16, body: &str) -> HttpReply {
    HttpReply { status, headers: Vec::new(), body: body.as_bytes().to_vec() }
}

#[test]
fn a_page_reads_when_the_answer_says_so() {
    let with = |value: Option<&str>| {
        let headers = value.map(|v| (String::from("Access-Control-Allow-Origin"), v.to_string())).into_iter().collect();
        HttpReply { status: 206, headers, body: vec![1] }
    };
    for (value, good) in [(Some("*"), true), (Some(PAGE), true), (Some("https://other.example.test"), false), (Some("null"), false), (None, false)] {
        let script = Script::new(vec![with(value)]);
        assert_eq!(page_may_read(&script, "https://s3.example.test/x?sig=1", PAGE).unwrap(), good, "{value:?}");
        let asked = script.asked.lock().unwrap();
        assert!(asked[0].headers.contains(&(String::from("origin"), PAGE.to_string())));
    }
    assert!(page_may_read(&Script::new(vec![reply(403, "")]), "https://s3.example.test/x", PAGE).is_err());
    assert!(page_may_read(&Script::default(), "https://s3.example.test/x", PAGE).is_err());
}

#[test]
fn a_page_has_a_secure_origin() {
    for (page, origin) in [
        ("https://Drive.Example.test/open/?x#y", Some("https://drive.example.test")),
        ("https://drive.example.test:8443", Some("https://drive.example.test:8443")),
        ("http://127.0.0.1:8080/", Some("http://127.0.0.1:8080")),
        ("http://links.localhost:8080/", Some("http://links.localhost:8080")),
        ("http://drive.example.test/", None),
        ("https:///x", None),
        ("https://a b/", None),
        ("https://user@host/", None),
        ("https://x</AllowedOrigin>/", None),
        ("javascript:alert(1)", None),
        ("", None),
    ] {
        assert_eq!(origin_of(page).as_deref(), origin, "{page}");
    }
}

#[test]
fn a_page_fetches_only_from_the_hosts_that_its_policy_names() {
    let url = "https://b1.s3.azlin.io/d-1/.azlin/shares/0.azs?X-Amz-Signature=1";
    for (policy, good) in [
        (None, true),
        (Some("script-src 'self'"), true),
        (Some("default-src 'none'; connect-src 'self' https://*.azlin.io; img-src blob:"), true),
        (Some("default-src 'none'; Connect-Src 'self' https:"), true),
        (Some("connect-src *"), true),
        (Some("connect-src b1.s3.azlin.io"), true),
        (Some("connect-src https://b1.s3.azlin.io/"), true),
        (Some("connect-src https://azlin.io"), false),
        (Some("connect-src https://*.azlin.io.example.test"), false),
        (Some("connect-src https://*.zlin.io"), false),
        (Some("connect-src http:"), false),
        (Some("connect-src 'self'"), false),
        (Some("connect-src"), false),
        (Some("default-src 'none'"), false),
        (Some("default-src https:"), true),
    ] {
        assert_eq!(policy_lets(policy, url), good, "{policy:?}");
    }
    // A star is for hosts below a name, and never for one that only ends like it.
    assert!(!policy_lets(Some("connect-src https://*.azlin.io"), "https://evilazlin.io/x"));
    assert!(!policy_lets(Some("connect-src https://*.azlin.io"), "https://azlin.io/x"));
}

/// The text is the one of the page itself: when its head changes its form, this says so.
#[test]
fn the_policy_that_a_page_carries_is_found() {
    let page = include_str!("../../link-page/page/index.html");
    let policy = policy_in(page).unwrap();
    assert!(policy_lets(Some(policy), "https://drive.s3.azlin.io/x"));
    assert!(!policy_lets(Some(policy), "https://s3.example.org/x"));
    assert_eq!(policy_in("<!DOCTYPE html><title>x</title>"), None);
}
