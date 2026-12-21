//! Tests of where a download may go.

use std::sync::Arc;

use azul_storage::Transport;

use super::*;
use crate::error::ForgeError;
use crate::secret::Secret;
use crate::testkit::{http_reply, ScriptedHttp};
use crate::transport::{part_request, ApiRoot, ApiTransport, HttpTransport};

fn names() -> Lookup {
    Arc::new(|host| match host {
        "s3.example" | "s4.example" => vec![IpAddr::from([203, 0, 114, 7])],
        "router.example" => vec![IpAddr::from([203, 0, 114, 7]), IpAddr::from([192, 168, 1, 1])],
        _ => Vec::new(),
    })
}

fn door(http: &Arc<ScriptedHttp>) -> HttpTransport {
    let root = ApiRoot::web("git.example").expect("root");
    HttpTransport::new(Arc::clone(http) as Arc<dyn Transport>, root, Some(Secret::new("TOKEN"))).with_lookup(names())
}

#[test]
fn an_address_inside_is_told_from_a_public_one() {
    for ip in [
        "127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1",
        "255.255.255.255", "198.18.0.1", "192.0.0.8", "240.0.0.1", "::1", "::", "fe80::1", "fc00::1", "fd12::1", "ff02::1",
        "::ffff:127.0.0.1", "::7f00:1", "64:ff9b::a9fe:a9fe", "2002:c0a8:0101::1",
    ] {
        assert!(is_inside(ip.parse().expect(ip)), "{ip}");
    }
    for ip in ["1.1.1.1", "140.82.121.3", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "::ffff:1.1.1.1", "64:ff9b::101:101"] {
        assert!(!is_inside(ip.parse().expect(ip)), "{ip}");
    }
}

#[test]
fn a_download_goes_on_to_a_public_host_without_the_token() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(302, &[("Location", "/other/place")], "")));
    http.push(Ok(http_reply(307, &[("Location", "https://s3.example/x?sig=1")], "")));
    http.push(Ok(http_reply(302, &[("Location", "https://s4.example/y")], "")));
    http.push(Ok(http_reply(206, &[("Content-Range", "bytes 0-2/3")], "abc")));
    let reply = door(&http).send(&part_request("a/b", 0, 9)).expect("the file");
    assert_eq!((reply.status, reply.body.as_slice()), (206, &b"abc"[..]));
    let calls = http.calls();
    let shape: Vec<(&str, bool)> = calls
        .iter()
        .map(|c| (c.url.as_str(), c.headers.iter().any(|(n, _)| n == "Authorization")))
        .collect();
    assert_eq!(
        shape,
        [
            ("https://git.example/a/b", true),
            ("https://git.example/other/place", false),
            ("https://s3.example/x?sig=1", false),
            ("https://s4.example/y", false),
        ]
    );
    assert!(calls.iter().all(|c| c.headers.iter().any(|(n, v)| n == "Range" && v == "bytes=0-9")));
}

#[test]
fn a_download_is_never_sent_into_a_private_network_or_off_https() {
    for bad in [
        "http://s3.example/x",
        "https://127.0.0.1/x",
        "https://169.254.169.254/latest/meta-data",
        "https://router.example/x",
        "https://unknown.example/x",
        "https://git.example@s3.example/x",
        "https://git.example.evil/x",
        "//s3.example/x",
        "x/y",
        "file:///etc/passwd",
        "https://s3.example/a b",
    ] {
        let http = Arc::new(ScriptedHttp::new());
        http.push(Ok(http_reply(302, &[("Location", bad)], "")));
        let error = door(&http).send(&part_request("a", 0, 9)).expect_err(bad);
        assert!(matches!(error, ForgeError::Limit(_)), "{bad}: {error}");
        assert_eq!(http.calls().len(), 1, "nothing was sent to {bad}");
    }
    let http = Arc::new(ScriptedHttp::new());
    for _ in 0..20 {
        http.push(Ok(http_reply(302, &[("Location", "/again")], "")));
    }
    assert!(door(&http).send(&part_request("a", 0, 9)).is_err());
    assert_eq!(http.calls().len(), MAX_HOPS + 1);
}

/// The addresses an API call went to and whether the token went along, and what came of it.
fn call(answers: &[(u16, &str)], request: &crate::transport::ApiRequest) -> (Vec<(String, bool)>, Result<u16, ForgeError>) {
    let http = Arc::new(ScriptedHttp::new());
    for (status, to) in answers {
        let headers: &[(&str, &str)] = if to.is_empty() { &[] } else { &[("Location", to)] };
        http.push(Ok(http_reply(*status, headers, "{}")));
    }
    let root = ApiRoot::forgejo("git.example").expect("root");
    let door = HttpTransport::new(Arc::clone(&http) as Arc<dyn Transport>, root, Some(Secret::new("TOKEN"))).with_lookup(names());
    let result = door.send(request).map(|r| r.status);
    let went = http
        .calls()
        .iter()
        .map(|c| (c.url.clone(), c.headers.iter().any(|(n, _)| n == "Authorization")))
        .collect();
    (went, result)
}

#[test]
fn an_api_call_follows_a_redirect_on_its_own_server_with_the_token() {
    let get = crate::transport::ApiRequest::get("repos/a/old");
    for to in ["/api/v1/repos/a/new", "https://git.example/api/v1/repos/a/new", "https://GIT.example:443/api/v1/repos/a/new"] {
        let (went, result) = call(&[(301, to), (200, "")], &get);
        assert_eq!((went.len(), result), (2, Ok(200)), "{to}");
        assert!(went[1].0.ends_with("/api/v1/repos/a/new") && went[1].1, "{to}");
    }
}

#[test]
fn an_api_call_never_leaves_its_server_and_says_where_it_was_sent() {
    let get = crate::transport::ApiRequest::get("user");
    for (to, named) in [
        ("https://s3.example/api/v1/user?sig=KEY", "https://s3.example/api/v1/user"),
        ("https://git.example:8443/api/v1/user", "https://git.example:8443/api/v1/user"),
        ("http://git.example/api/v1/user", "http://git.example/api/v1/user"),
        ("http://git.example:443/api/v1/user", "http://git.example:443/api/v1/user"),
        ("//s3.example/x", "//s3.example/x"),
        ("https://git.example.s3.example/x", "https://git.example.s3.example/x"),
        ("https://git.example@s3.example/x", "https://s3.example/x"),
        ("https://git.example\\@s3.example/x", "s3.example/x"),
        ("https://169.254.169.254/latest", "https://169.254.169.254/latest"),
        ("ftp://git.example/x", "ftp://git.example/x"),
        ("other", "other"),
        ("https://evil.example/@github.com/login", "https://evil.example/@github.com/login"),
    ] {
        for size in [get.clone(), get.clone().listing()] {
            let (went, result) = call(&[(302, to), (200, "")], &size);
            // One call: not to the other address, with or without the token.
            assert_eq!(went, [(String::from("https://git.example/api/v1/user"), true)], "{to}");
            let error = result.expect_err(to).to_string();
            assert!(error.contains(named) && !error.contains("KEY"), "{to}: {error}");
        }
    }
}

#[test]
fn a_chain_of_redirects_on_one_server_ends_after_five() {
    let get = crate::transport::ApiRequest::get("user");
    let (went, result) = call(&[(302, "/1"), (302, "/2"), (302, "/3"), (302, "/4"), (302, "/5"), (200, "")], &get);
    assert_eq!((went.len(), result), (6, Ok(200)), "five are followed");
    let (went, result) = call(&[(302, "/1"), (302, "/2"), (302, "/3"), (302, "/4"), (302, "/5"), (302, "/6"), (200, "")], &get);
    assert_eq!(went.len(), 6, "the sixth is not");
    assert!(result.expect_err("too many").to_string().contains("https://git.example/6"));
}

#[test]
fn a_change_is_sent_on_only_as_the_same_change() {
    let body = serde_json::json!({"title": "x"});
    let post = crate::write::json_request(crate::transport::ApiMethod::Post, "repos/a/old/issues", &body).expect("post");
    let (went, result) = call(&[(307, "/api/v1/repos/a/new/issues"), (201, "")], &post);
    assert_eq!((went.len(), result), (2, Ok(201)));
    let (went, result) = call(&[(301, "/api/v1/repos/a/new/issues"), (200, "")], &post);
    assert_eq!(went.len(), 1);
    assert!(result.is_err());
}

#[test]
fn the_log_of_a_job_comes_from_another_server_without_the_token() {
    let log = crate::transport::ApiRequest::get("repos/a/b/actions/jobs/1/logs").download();
    let (went, result) = call(&[(302, "https://s3.example/log?sig=1"), (200, "")], &log);
    assert_eq!(result, Ok(200));
    assert_eq!(went.iter().map(|(_, token)| *token).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn a_redirect_that_names_no_address_is_no_answer() {
    let bare = crate::write::bare_request(crate::transport::ApiMethod::Delete, "repos/a/b/issues/comments/1");
    for status in [300, 301, 302, 303, 305, 307, 308] {
        assert!(call(&[(status, "")], &bare).1.is_err(), "{status}: nothing was deleted");
    }
    let get = crate::transport::ApiRequest::get("user");
    assert_eq!(call(&[(304, "")], &get).1, Ok(304));
    assert!(call(&[(302, "")], &get.download()).1.is_err());
}
