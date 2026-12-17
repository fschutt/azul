use std::{io::Cursor, sync::Arc, thread};

use super::*;
use crate::{
    http::Request,
    testkit::{plan, rig, runner, test_limits, Rig},
};

/// A runner with one live version of the fake app, ready.
fn live(rig: &Rig, limits_toml: &str) -> Arc<Runner> {
    let runner = runner(rig);
    runner.add(plan(rig, 1, limits_toml, "")).unwrap();
    let instance = runner.lookup("blog.test", Some(1)).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    for _ in 0..200 {
        if runner.lookup("blog.test", None).is_ok() {
            return runner;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("the version did not become live");
}

fn request(method: &str, target: &str, headers: &[(&str, &str)]) -> Request {
    let mut all: Vec<(String, String)> = vec![("X-Azrun-Site".to_string(), "blog.test".to_string())];
    all.extend(headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
    Request { method: method.to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: all }
}

/// Serves a request whose body is `body`; returns the head, the body of the answer and whether the request body was read.
fn visit(runner: &Runner, request: &Request, body: &[u8]) -> (String, Vec<u8>, bool) {
    let mut out = Vec::new();
    let consumed = serve(runner, request, &mut Cursor::new(body.to_vec()), &mut out);
    let at = out.windows(4).position(|window| window == b"\r\n\r\n").map_or(out.len(), |at| at + 4);
    (String::from_utf8_lossy(&out[..at]).into_owned(), out[at..].to_vec(), consumed)
}

fn status_of(head: &str) -> u16 {
    head.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0)
}

#[test]
fn a_get_reaches_the_app_with_the_headers_an_app_behind_a_proxy_needs() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let get = request("GET", "/echo?x=1", &[("Host", "blog.test"), ("Cookie", "a=b"), ("X-Forwarded-For", "203.0.113.9"), ("X-Forwarded-Proto", "https"), ("Connection", "keep-alive"), ("Upgrade", "websocket"), ("X-Azrun-Version", "1")]);
    let (head, body, consumed) = visit(&runner, &get, b"");
    let text = String::from_utf8(body).unwrap();
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(consumed);
    assert!(text.starts_with("GET /echo?x=1\n"), "{text}");
    for wanted in ["Host: blog.test", "Cookie: a=b", "X-Forwarded-For: 203.0.113.9", "X-Forwarded-Proto: https", "X-Forwarded-Host: blog.test", "Connection: close"] {
        assert!(text.lines().any(|line| line == wanted), "{wanted} is sent: {text}");
    }
    assert!(text.lines().any(|line| line.starts_with("X-Request-Id: ") && line.len() == "X-Request-Id: ".len() + 16), "{text}");
    for unwanted in ["X-Azrun", "Upgrade", "keep-alive", "Content-Length"] {
        assert!(!text.contains(unwanted), "{unwanted} stays behind: {text}");
    }
    runner.shutdown();
}

#[test]
fn a_request_without_forwarded_headers_gets_the_host_of_the_site_and_plain_http() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (_, body, _) = visit(&runner, &request("GET", "/echo", &[("X-Request-Id", "from-the-proxy_1.2")]), b"");
    let text = String::from_utf8(body).unwrap();
    for wanted in ["Host: blog.test", "X-Forwarded-Proto: http", "X-Forwarded-Host: blog.test", "X-Request-Id: from-the-proxy_1.2"] {
        assert!(text.lines().any(|line| line == wanted), "{wanted}: {text}");
    }
    let (_, body, _) = visit(&runner, &request("GET", "/echo", &[("X-Request-Id", "no good id!")]), b"");
    let text = String::from_utf8(body).unwrap();
    assert!(!text.contains("no good id"), "an id with a space is replaced: {text}");
    runner.shutdown();
}

#[test]
fn a_post_body_arrives_whole_with_its_length_whether_it_was_sent_with_a_length_or_in_chunks() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, consumed) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "11"), ("Content-Type", "text/plain")]), b"hello world");
    let text = String::from_utf8(body).unwrap();
    assert!(status_of(&head) == 200 && consumed, "{head}");
    assert!(text.starts_with("POST /echo\n") && text.ends_with("\n\nhello world"), "{text}");
    assert!(text.lines().any(|line| line == "Content-Length: 11"), "{text}");
    let (_, body, _) = visit(&runner, &request("POST", "/echo", &[("Transfer-Encoding", "chunked")]), b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n");
    let text = String::from_utf8(body).unwrap();
    assert!(text.ends_with("\n\nhello world") && text.lines().any(|line| line == "Content-Length: 11") && !text.contains("chunked"), "{text}");
    let (_, body, _) = visit(&runner, &request("POST", "/echo", &[]), b"");
    assert!(String::from_utf8(body).unwrap().lines().any(|line| line == "Content-Length: 0"), "a POST always has a length");
    runner.shutdown();
}

#[test]
fn a_body_over_one_megabyte_is_kept_in_a_file_of_the_runner_that_is_gone_afterwards() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let big = vec![b'z'; 3 * 1024 * 1024 + 17];
    let length = big.len().to_string();
    let (head, body, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", &length)]), &big);
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(body.ends_with(&big), "the app got all {} bytes", big.len());
    let left: Vec<_> = std::fs::read_dir(rig.ctx.home.join("spool")).map(|read| read.flatten().collect()).unwrap_or_default();
    assert!(left.is_empty(), "the spool is empty after the request: {left:?}");
    runner.shutdown();
}

#[test]
fn a_body_over_the_limit_of_the_site_is_refused_with_413_before_it_is_read() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, body_mb = 1");
    let (head, body, consumed) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "2097152")]), b"");
    assert_eq!(status_of(&head), 413, "{head}");
    assert!(String::from_utf8_lossy(&body).contains("over 1 MiB"), "{}", String::from_utf8_lossy(&body));
    assert!(!consumed, "the body was not read");
    let chunks = format!("{:x}\r\n{}\r\n0\r\n\r\n", 2 * 1024 * 1024, "a".repeat(2 * 1024 * 1024));
    let (head, _, _) = visit(&runner, &request("POST", "/echo", &[("Transfer-Encoding", "chunked")]), chunks.as_bytes());
    assert_eq!(status_of(&head), 413, "a chunked body is counted as it comes: {head}");
    let (head, body, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "1048576"), ("Expect", "100-continue")]), &vec![b'q'; 1_048_576]);
    assert!(head == "HTTP/1.1 100 Continue\r\n\r\n" && body.starts_with(b"HTTP/1.1 200"), "{head}");
    let (head, _, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "9999999"), ("Expect", "100-continue")]), b"");
    assert!(head.starts_with("HTTP/1.1 413"), "no 100 Continue for a body that will be refused: {head}");
    runner.shutdown();
}

#[test]
fn the_answer_loses_the_headers_that_name_the_software_and_keeps_every_cookie() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, _) = visit(&runner, &request("GET", "/headers", &[]), b"");
    assert_eq!(body, b"headers");
    assert!(!head.to_ascii_lowercase().contains("x-powered-by") && !head.to_ascii_lowercase().contains("\r\nserver:"), "{head}");
    assert_eq!(head.matches("Set-Cookie: ").count(), 2, "{head}");
    assert!(head.contains("X-Kept: yes\r\n") && head.contains("Content-Length: 7\r\n"), "{head}");
    assert_eq!(head.matches("Connection: close").count(), 1, "{head}");
    runner.shutdown();
}

#[test]
fn bodies_end_by_their_length_or_with_the_connection_and_a_head_request_has_none() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, _) = visit(&runner, &request("GET", "/big?n=100000", &[]), b"");
    assert!(head.contains("Content-Length: 100000\r\n") && body.len() == 100_000, "{head}");
    let (head, body, _) = visit(&runner, &request("GET", "/nolen?n=1000", &[]), b"");
    assert!(!head.contains("Content-Length") && body.len() == 1000, "{head}");
    let (head, body, _) = visit(&runner, &request("HEAD", "/big?n=10", &[]), b"");
    assert!(status_of(&head) == 200 && body.is_empty(), "{head}");
    runner.shutdown();
}

#[test]
fn an_app_that_does_not_answer_in_time_gives_504_and_is_restarted() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, request_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let began = Instant::now();
    let (head, body, _) = visit(&runner, &request("GET", "/hang", &[]), b"");
    assert_eq!(status_of(&head), 504, "{head}");
    assert!(head.contains("Retry-After: 30\r\n") && String::from_utf8_lossy(&body).contains("within 1 seconds"), "{head}");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    for _ in 0..400 {
        if instance.view()["restarts"].as_u64().unwrap_or(0) >= 1 && instance.state() == crate::instance::State::Ready {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(instance.view()["last_end"].as_str().unwrap().contains("a request ran over its time"), "{}", instance.view());
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert_eq!(status_of(&head), 200, "the new process answers: {head}");
    runner.shutdown();
}

#[test]
fn a_request_that_cannot_be_served_gets_a_status_and_a_sentence() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let without_site = Request { method: "GET".to_string(), target: "/".to_string(), version: "HTTP/1.1".to_string(), headers: vec![] };
    assert_eq!(status_of(&visit(&runner, &without_site, b"").0), 400);
    let unknown = Request { headers: vec![("X-Azrun-Site".to_string(), "other.test".to_string())], ..without_site.clone() };
    let (head, body, _) = visit(&runner, &unknown, b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n") && String::from_utf8_lossy(&body).contains("other.test is not announced"), "{head}");
    assert_eq!(status_of(&visit(&runner, &request("GET", "/", &[("X-Azrun-Version", "9")]), b"").0), 404);
    assert_eq!(status_of(&visit(&runner, &request("GET", "/", &[("X-Azrun-Version", "x")]), b"").0), 400);
    let conflicting = request("POST", "/", &[("Content-Length", "3"), ("Transfer-Encoding", "chunked")]);
    assert_eq!(status_of(&visit(&runner, &conflicting, b"abc").0), 400, "a length and chunking together are refused");
    runner.shutdown();
}

#[test]
fn a_busy_site_turns_a_visitor_away_when_the_queue_is_full_or_the_wait_is_over() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, queue = 0, queue_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let held = instance.gate().acquire(1, 10, Duration::from_secs(1)).unwrap();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n") && String::from_utf8_lossy(&body).contains("queue is full"), "{head}");
    drop(held);
    runner.shutdown();
    let rig = crate::testkit::rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, queue = 5, queue_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let held = instance.gate().acquire(1, 10, Duration::from_secs(1)).unwrap();
    let began = Instant::now();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && String::from_utf8_lossy(&body).contains("busy: try again"), "{head}");
    assert!(began.elapsed() >= Duration::from_millis(900) && began.elapsed() < Duration::from_secs(8), "{:?}", began.elapsed());
    drop(held);
    assert_eq!(status_of(&visit(&runner, &request("GET", "/ok", &[]), b"").0), 200, "the place is free again");
    runner.shutdown();
}

#[test]
fn the_log_has_one_line_for_each_request_without_the_query() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let _ = visit(&runner, &request("GET", "/echo?token=hunter2", &[("Cookie", "session=abc"), ("X-Forwarded-For", "203.0.113.9")]), b"");
    let instance = runner.lookup("blog.test", None).unwrap();
    let lines = instance.logs().tail(50);
    let line = lines.iter().find(|line| line.contains(" request ") && line.contains("GET /echo 200")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(line.contains("ms ") && line.contains("B v1"), "{line}");
    for secret in ["hunter2", "abc", "203.0.113.9"] {
        assert!(!lines.iter().any(|line| line.contains(secret)), "{secret} is not logged: {lines:?}");
    }
    runner.shutdown();
}

#[test]
fn an_app_that_is_still_starting_answers_503_and_a_stopped_version_answers_503() {
    let rig = rig(test_limits());
    let runner = crate::testkit::runner(&rig);
    runner.add(plan(&rig, 1, "memory_mb = 64", "AZRUN_FAKE_APP_START_DELAY_MS = \"1500\"")).unwrap();
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n"), "no version is live while the first one starts: {head}");
    let instance = runner.lookup("blog.test", Some(1)).unwrap();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[("X-Azrun-Version", "1")]), b"");
    assert!(status_of(&head) == 503 && String::from_utf8_lossy(&body).contains("starting"), "{head}");
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    runner.stop_version("blog.test", 1).unwrap();
    assert!(instance.wait_ended(Duration::from_secs(10)));
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[("X-Azrun-Version", "1")]), b"");
    assert_eq!(status_of(&head), 503);
    runner.shutdown();
}
