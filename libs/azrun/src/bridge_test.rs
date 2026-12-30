use std::io::Cursor;

use super::*;
use crate::testkit::{live, network, pauses, running, test_limits, Running, Scratch};

fn link(running: &Running) -> Link {
    Link::new(running.socket.clone(), running.network.clone())
}

fn request(method: &str, target: &str, headers: &[(&str, &str)]) -> Request {
    Request { method: method.to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect() }
}

fn visit() -> Visit<'static> {
    Visit { site: "blog.test", version: None, peer: "203.0.113.9".parse().unwrap(), https: true, body_cap: 1024 * 1024, wait: Duration::from_secs(30), pause: Duration::from_secs(30), add_headers: &[], error_page: None, ahead: None, patient: false }
}

/// Before 2026-12-29 this side ended each pause after 30 seconds, whatever `read-seconds` of the proxy said.
#[test]
fn an_upload_that_stops_for_45_seconds_goes_on_where_60_are_allowed_and_the_runner_hears_the_same_number() {
    for (seconds, whole) in [(30, false), (60, true)] {
        let visit = Visit { pause: Duration::from_secs(seconds), ..visit() };
        let (mut visitor, clock) = pauses(&[0, 45, 0]);
        let came = http::copy_fixed(&mut body_of(&mut visitor, &visit, clock), 30, &mut Vec::new());
        assert_eq!((came.is_ok(), came.is_err_and(|error| error.is_timeout())), (whole, !whole), "{seconds} seconds");
        // What the visitor says of it himself stays behind.
        let head = runner_head(&request("POST", "/", &[("Host", "blog.test"), (PAUSE, "3600"), (HEADER, "of-the-visitor")]), &network(7), &visit, &Framing::Fixed(30));
        let told = http::read_request(&mut Cursor::new(head.as_bytes()), 65_536).unwrap();
        assert_eq!((head.matches(PAUSE).count(), pause_of(&told)), (1, Some(visit.pause)), "{head}");
        assert_eq!((head.matches(HEADER).count(), told.header(HEADER)), (1, Some(network(7).as_str())), "{head}");
    }
    assert!(!runner_head(&request("GET", "/", &[("Host", "blog.test")]), &network(7), &visit(), &Framing::None).contains(PAUSE), "a request without a body needs none");
}

/// Relays a request and returns the status, the head, the body and the report.
fn pass(running: &Running, request: &Request, body: &[u8], visit: &Visit<'_>) -> (u16, String, Vec<u8>, Relayed) {
    let mut out = Vec::new();
    let relayed = relay(&link(running), request, &mut Cursor::new(body.to_vec()), &mut out, visit);
    let at = out.windows(4).position(|window| window == b"\r\n\r\n").map_or(out.len(), |at| at + 4);
    let head = String::from_utf8_lossy(&out[..at]).into_owned();
    (head.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0), head, out[at..].to_vec(), relayed)
}

#[test]
fn the_files_of_a_version_become_a_tree_of_hard_links_in_the_order_of_the_table() {
    let scratch = Scratch::new("tree");
    let dir = scratch.path();
    std::fs::create_dir_all(dir.join("f")).unwrap();
    std::fs::write(dir.join("sdt.toml"), "meta").unwrap();
    for (number, text) in ["index", "style", "deep"].iter().enumerate() {
        std::fs::write(dir.join("f").join(number.to_string()), text).unwrap();
    }
    let names: Vec<String> = ["files/index.php", "files/wp-content/style.css", "files/wp-content/themes/a/deep.php"].iter().map(|name| (*name).to_string()).collect();
    assert_eq!(materialize(dir, &names, None).unwrap(), 3);
    assert_eq!(std::fs::read_to_string(dir.join("tree/wp-content/themes/a/deep.php")).unwrap(), "deep");
    assert_eq!(std::fs::read_to_string(dir.join("tree/index.php")).unwrap(), "index");
    use std::os::unix::fs::MetadataExt;
    assert_eq!(std::fs::metadata(dir.join("tree/index.php")).unwrap().ino(), std::fs::metadata(dir.join("f/0")).unwrap().ino(), "the bytes exist once");
    assert_eq!(std::fs::metadata(dir.join("tree/index.php")).unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(std::fs::metadata(dir.join("tree/wp-content")).unwrap().permissions().mode() & 0o777, 0o750);
    assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o750);
    assert!(!dir.join("tree.partial").exists());
    assert_eq!(materialize(dir, &names, None).unwrap(), 3, "a second call finds the tree finished");
}

#[test]
fn a_tree_that_lost_its_modes_is_healed_when_it_is_asked_for_again() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("tree-heal");
    let dir = scratch.path();
    std::fs::create_dir_all(dir.join("f")).unwrap();
    std::fs::write(dir.join("sdt.toml"), "meta").unwrap();
    std::fs::write(dir.join("f/0"), "x").unwrap();
    let names = vec!["files/a/index.php".to_string()];
    // The group of the test itself: a user may give a file only to a group it is in.
    let group = std::fs::metadata(dir).unwrap().gid();
    materialize(dir, &names, Some(group)).unwrap();
    assert_eq!(heal_shares(dir, group).unwrap(), 0, "nothing to do for a tree that is as it was made");
    let all = [("sdt.toml", 0o640), ("tree", 0o750), ("tree/a", 0o750), ("tree/a/index.php", 0o640), (".", 0o750)];
    for (name, _) in all {
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::os::unix::fs::symlink("/etc", dir.join("tree/link")).unwrap();
    assert_eq!(materialize(dir, &names, Some(group)).unwrap(), 1);
    for (name, mode) in all {
        let meta = std::fs::metadata(dir.join(name)).unwrap();
        assert_eq!((meta.permissions().mode() & 0o777, meta.gid()), (mode, group), "{name}");
    }
}

#[test]
fn a_name_that_is_no_plain_path_or_a_file_that_is_missing_is_refused_and_leaves_no_tree() {
    let scratch = Scratch::new("tree-bad");
    let dir = scratch.path();
    std::fs::create_dir_all(dir.join("f")).unwrap();
    std::fs::write(dir.join("f/0"), "x").unwrap();
    for bad in ["files/../escape.php", "files//double.php", "files/a/./b.php", "files", "index.php", "files/back\\slash.php"] {
        let error = materialize(dir, &[bad.to_string()], None).unwrap_err();
        assert!(error.contains("path") || error.contains("entry"), "{bad}: {error}");
        assert!(!dir.join("tree").exists(), "{bad}");
    }
    let error = materialize(dir, &["files/a.php".to_string(), "files/b.php".to_string()], None).unwrap_err();
    assert!(error.contains("f/1 is missing") && error.contains("not decoded"), "{error}");
    assert!(!dir.join("tree").exists());
}

#[test]
fn the_group_of_the_runner_is_read_from_the_group_file() {
    assert!(group_id("root").is_some() || group_id("wheel").is_some(), "a machine has the group of its administrator");
    assert_eq!(group_id("no-such-group-azrun-test"), None);
}

#[test]
fn a_get_gets_the_headers_the_proxy_knows_and_loses_the_ones_the_visitor_must_not_decide() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let get = request(
        "GET",
        "/echo?q=1",
        &[
            ("Host", "blog.test"),
            ("X-Forwarded-For", "6.6.6.6"),
            ("X-Forwarded-Proto", "http"),
            ("Forwarded", "for=6.6.6.6"),
            ("X-Real-IP", "6.6.6.6"),
            ("Range", "bytes=0-5"),
            ("If-None-Match", "\"abc\""),
            ("If-Range", "\"abc\""),
            ("If-Match", "\"abc\""),
            ("Via", "1.1 evil"),
            ("Proxy-Authorization", "x"),
            ("X-Azrun-Site", "other.test"),
            // PHP reads each of them as HTTP_X_AZPROXY_...
            ("X-Azproxy.Everybody", "1"),
            ("X_Azproxy-Ahead", "0123456789abcdef0123"),
            ("X-Original-URL", "/planted/"),
            ("X_Rewrite_URL", "/planted/"),
            ("X-Middleware-Subrequest", "planted"),
            ("Client-IP", "6.6.6.6"),
            ("CF-Connecting-IP", "6.6.6.6"),
            ("X-HTTP-Method-Override", "DELETE"),
            ("X-CSRF-Token", "of-the-page"),
            ("Cookie", "azp-bucket=7; wordpress_logged_in=abc; azp-preview=1; _ga=x"),
            ("Accept-Encoding", "br, gzip;q=0.8"),
            ("Accept", "text/html"),
        ],
    );
    let (status, head, body, relayed) = pass(&running, &get, b"", &visit());
    let text = String::from_utf8(body).unwrap();
    assert_eq!(status, 200, "{head}");
    assert!(relayed.body_read && !relayed.refused && relayed.bytes as usize == text.len());
    for wanted in ["Host: blog.test", "X-Forwarded-For: 203.0.113.9", "X-Forwarded-Proto: https", "X-Forwarded-Host: blog.test", "Cookie: wordpress_logged_in=abc; _ga=x", "Accept-Encoding: gzip", "Accept: text/html", "If-None-Match: \"abc\"", "X-CSRF-Token: of-the-page"] {
        assert!(text.lines().any(|line| line == wanted), "{wanted}: {text}");
    }
    for unwanted in ["6.6.6.6", "Forwarded: ", "X-Real-IP", "Range", "If-Range", "If-Match", "evil", "Proxy-Authorization", "other.test", "azp-bucket", "azp-preview", "X-Azrun", "Everybody", "Ahead", "planted", "DELETE"] {
        assert!(!text.contains(unwanted), "{unwanted} is removed: {text}");
    }
    assert!(text.lines().filter(|line| line.starts_with("X-Request-Id: ")).all(|line| line.len() == 14 + 32), "{text}");
}

#[test]
fn a_preview_version_is_asked_for_by_number_and_the_headers_of_the_site_are_added_to_the_answer() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let added = [("Referrer-Policy".to_string(), "no-referrer".to_string())];
    let mut visit = visit();
    visit.version = Some(1);
    visit.add_headers = &added;
    let (status, head, _, _) = pass(&running, &request("GET", "/headers", &[("Host", "blog.test")]), b"", &visit);
    assert_eq!(status, 200);
    assert!(head.contains("Referrer-Policy: no-referrer\r\n") && head.contains("X-Kept: yes\r\n") && !head.to_ascii_lowercase().contains("x-azrun"), "{head}");
    assert_eq!(head.matches("Connection: close").count(), 1, "{head}");
    visit.version = None;
    let (_, _, _, relayed) = pass(&running, &request("GET", "/ok", &[("Host", "blog.test")]), b"", &visit);
    assert_eq!((relayed.refused, relayed.version), (false, Some(1)), "the runner says who answered");
    visit.version = Some(9);
    let (status, _, body, relayed) = pass(&running, &request("GET", "/ok", &[("Host", "blog.test")]), b"", &visit);
    assert_eq!(status, 404, "{}", String::from_utf8_lossy(&body));
    assert!(relayed.refused && relayed.version.is_none());
}

#[test]
fn a_body_goes_through_with_its_length_or_in_chunks_and_a_head_request_has_no_body() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let post = request("POST", "/echo", &[("Host", "blog.test"), ("Content-Length", "11"), ("Content-Type", "text/plain")]);
    let (status, _, body, _) = pass(&running, &post, b"hello world", &visit());
    let text = String::from_utf8(body).unwrap();
    assert!(status == 200 && text.ends_with("\n\nhello world") && text.lines().any(|line| line == "Content-Length: 11"), "{text}");
    let chunked = request("POST", "/echo", &[("Host", "blog.test"), ("Transfer-Encoding", "chunked")]);
    let (status, _, body, relayed) = pass(&running, &chunked, b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n", &visit());
    let text = String::from_utf8(body).unwrap();
    assert!(status == 200 && text.ends_with("\n\nhello world") && text.lines().any(|line| line == "Content-Length: 11"), "{text}");
    assert!(relayed.body_read);
    let (status, head, body, _) = pass(&running, &request("HEAD", "/big?n=10", &[("Host", "blog.test")]), b"", &visit());
    assert!(status == 200 && body.is_empty(), "{head}");
    let (_, head, body, relayed) = pass(&running, &request("GET", "/nolen?n=5000", &[("Host", "blog.test")]), b"", &visit());
    assert_eq!(body.len(), 5000, "an answer that ends with the connection is passed whole");
    assert!(relayed.whole && !head.contains("chunked"), "{head}");
}

#[test]
fn an_answer_that_the_app_broke_off_is_not_whole() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    for path in ["/half", "/halfchunks"] {
        let (status, _, body, relayed) = pass(&running, &request("GET", path, &[("Host", "blog.test")]), b"", &visit());
        assert_eq!((status, body.as_slice(), relayed.bytes, relayed.whole), (200, &b"0123456789"[..], 10, false), "{path}");
    }
    let (_, _, _, relayed) = pass(&running, &request("GET", "/big?n=70000", &[("Host", "blog.test")]), b"", &visit());
    assert!(relayed.whole);
}

#[test]
fn a_body_over_the_limit_of_the_site_is_a_413_and_nothing_goes_to_the_runner() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let mut small = visit();
    small.body_cap = 10;
    let (status, _, body, relayed) = pass(&running, &request("POST", "/echo", &[("Host", "blog.test"), ("Content-Length", "11")]), b"hello world", &small);
    assert_eq!(status, 413, "{}", String::from_utf8_lossy(&body));
    assert!(!relayed.body_read && relayed.refused);
    let (status, _, _, _) = pass(&running, &request("POST", "/echo", &[("Host", "blog.test"), ("Transfer-Encoding", "chunked")]), b"6\r\nhello \r\n6\r\nworld!\r\n0\r\n\r\n", &small);
    assert_eq!(status, 413, "a chunked body is counted as it comes");
    let (status, head, _, _) = pass(&running, &request("POST", "/echo", &[("Host", "blog.test"), ("Content-Length", "11"), ("Expect", "100-continue")]), b"hello world", &visit());
    assert_eq!(status, 100, "the visitor is told to go on: {head}");
    let (status, _, _, _) = pass(&running, &request("POST", "/echo", &[("Content-Length", "1"), ("Transfer-Encoding", "chunked")]), b"x", &visit());
    assert_eq!(status, 400, "a length and chunking together are refused");
}

#[test]
fn an_answer_the_runner_made_itself_shows_the_page_of_the_site() {
    let running = running(test_limits());
    let page = b"<p>Back in a moment</p>".to_vec();
    let mut with_page = visit();
    with_page.error_page = Some(&page);
    let (status, head, body, relayed) = pass(&running, &request("GET", "/", &[("Host", "blog.test")]), b"", &with_page);
    assert_eq!(status, 503, "no version is announced yet: {head}");
    assert!(head.contains("Content-Type: text/html") && head.contains("Retry-After: 5\r\n") && head.contains("no-store"), "{head}");
    assert_eq!(body, page);
    assert!(relayed.refused);
    let (status, head, body, _) = pass(&running, &request("GET", "/", &[("Host", "blog.test")]), b"", &visit());
    assert!(status == 503 && head.contains("text/plain") && String::from_utf8_lossy(&body).contains("is not announced"), "{head}");
}

#[test]
fn a_runner_that_is_not_there_gives_503_with_a_retry_time() {
    let scratch = Scratch::new("bridge-down");
    let down = Link::new(scratch.path().join("no-socket"), network(1));
    assert!(!down.alive());
    let mut out = Vec::new();
    let relayed = relay(&down, &request("GET", "/", &[("Host", "blog.test")]), &mut Cursor::new(Vec::new()), &mut out, &visit());
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 503") && text.contains("Retry-After: 5\r\n") && text.contains("app runner does not answer"), "{text}");
    assert_eq!((relayed.status, relayed.refused), (503, true));
}

#[test]
fn a_site_name_or_target_that_could_break_the_head_is_refused() {
    let running = running(test_limits());
    let mut bad_site = visit();
    bad_site.site = "blog.test\r\nX-Evil: 1";
    let (status, _, _, _) = pass(&running, &request("GET", "/", &[("Host", "blog.test")]), b"", &bad_site);
    assert_eq!(status, 400);
    let (status, _, _, _) = pass(&running, &request("GET", "/a b", &[("Host", "blog.test")]), b"", &visit());
    assert_eq!(status, 400);
    let (status, _, _, _) = pass(&running, &request("get", "/", &[("Host", "blog.test")]), b"", &visit());
    assert_eq!(status, 400);
}

#[test]
fn the_calls_of_the_proxy_announce_switch_restart_and_stop_and_the_sentence_of_a_refusal_comes_back() {
    let running = running(test_limits());
    let link = link(&running);
    assert!(link.alive());
    let dir = crate::testkit::version_dir(&running.rig, 2, "memory_mb = 64", "", "");
    let call = Announce { site: "blog.test".to_string(), version: 2, dir, mode: crate::plan::Mode::Candidate, secrets: vec![("APP_SECRET".to_string(), "abc".to_string())], relay: None, outside: None, apart: false };
    assert_eq!(link.announce(&call).unwrap()["mode"], "candidate");
    running.runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!(link.switch("blog.test", 2).unwrap()["version"], 2);
    let state = link.state_within(Duration::from_secs(30)).unwrap();
    assert_eq!(state["sites"]["blog.test"]["live"], 2);
    // the watch of azproxy reads these three
    assert!(state["began_ms"].as_u64().is_some_and(|began| (1..=crate::logs::now_ms()).contains(&began)), "{}", state["began_ms"]);
    assert_eq!((&state["sites"]["blog.test"]["refused"]["all"], &state["functions_refused"]["all"]), (&serde_json::json!(0), &serde_json::json!(0)));
    assert!(link.logs("blog.test", 20).unwrap().contains("v2 is live"));
    link.restart("blog.test", 2).unwrap();
    let error = link.switch("blog.test", 7).unwrap_err();
    assert!(error.contains("answered 404") && error.contains("has no version 7"), "{error}");
    assert!(link.state(Some("nobody.test")).unwrap_err().contains("is not announced"));
    link.stop("blog.test", 2).unwrap();
}
