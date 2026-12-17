use std::{io::Write, time::Duration};

use azlin_sdt::sitemeta::Mode as SdtMode;

use super::*;
use crate::{
    client,
    limits::Limits,
    plan::Announce,
    testkit::{rig, test_limits, version_dir, Rig, Scratch},
};

struct Running {
    rig: Rig,
    runner: Arc<Runner>,
    server: Server,
    socket: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.server.stop();
        self.runner.shutdown();
        self.server.wait();
    }
}

fn running(limits: Limits) -> Running {
    let rig = rig(limits);
    let runner = Runner::start(Arc::clone(&rig.ctx), SdtMode::Author);
    let socket = rig.scratch.path().join("s");
    let listener = bind(&socket).unwrap();
    let server = Server::spawn(Arc::clone(&runner), listener, socket.clone());
    Running { rig, runner, server, socket }
}

fn announce(running: &Running, version: u64, mode: &str) {
    let dir = version_dir(&running.rig, version, "memory_mb = 64", "", "");
    let body = serde_json::json!({ "site": "blog.test", "version": version, "dir": dir.display().to_string(), "mode": mode, "secrets": { "APP_SECRET": "s3cret-value" } }).to_string();
    let reply = client::post_json(&running.socket, "/v1/version", &body).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
}

fn visitor(running: &Running, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> client::Reply {
    let mut all = vec![("X-Azrun-Site", "blog.test")];
    all.extend_from_slice(headers);
    client::call(&running.socket, method, target, &all, body, Duration::from_secs(30)).unwrap()
}

fn live(running: &Running, version: u64) {
    announce(running, version, "live");
    for _ in 0..400 {
        if running.runner.lookup("blog.test", None).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the version did not become live");
}

#[test]
fn a_visitor_request_goes_through_the_socket_to_the_app_and_back() {
    let running = running(test_limits());
    live(&running, 1);
    let reply = visitor(&running, "GET", "/echo?a=1", &[("Host", "blog.test"), ("X-Forwarded-Proto", "https")], b"");
    assert_eq!(reply.status, 200);
    assert!(reply.text().contains("X-Forwarded-Proto: https"), "{}", reply.text());
    let reply = visitor(&running, "POST", "/echo", &[("Content-Type", "text/plain")], b"posted text");
    assert!(reply.text().ends_with("\n\nposted text"), "{}", reply.text());
    let reply = visitor(&running, "GET", "/headers", &[], b"");
    assert_eq!(reply.header("X-Kept"), Some("yes"));
    assert_eq!(reply.headers.iter().filter(|(name, _)| name == "Set-Cookie").count(), 2);
    assert_eq!(reply.header("Server"), None);
}

#[test]
fn the_calls_work_over_the_socket_and_the_state_names_the_live_version() {
    let running = running(test_limits());
    live(&running, 1);
    let state = client::get(&running.socket, "/v1/state").unwrap().json().unwrap();
    assert_eq!(state["sites"]["blog.test"]["live"], 1);
    let logs = client::get(&running.socket, "/v1/logs?site=blog.test&lines=50").unwrap();
    assert!(logs.text().contains("v1 is live"), "{}", logs.text());
    let missing = client::get(&running.socket, "/v1/unknown").unwrap();
    assert_eq!(missing.status, 404);
    assert!(missing.json().unwrap()["error"].as_str().unwrap().contains("is no call"));
}

#[test]
fn a_refusal_reaches_the_caller_although_the_body_was_not_read() {
    let running = running(test_limits());
    let big = vec![b'x'; 600 * 1024];
    let reply = client::call(&running.socket, "POST", "/v1/unknown", &[], &big, Duration::from_secs(30)).unwrap();
    assert_eq!(reply.status, 404, "{}", reply.text());
    let reply = visitor(&running, "POST", "/echo", &[], &big);
    assert_eq!(reply.status, 503, "no version is announced yet: {}", reply.text());
    assert_eq!(reply.header("Retry-After"), Some("5"));
}

#[test]
fn a_head_that_is_no_http_or_too_long_is_answered_and_the_connection_ends() {
    let running = running(Limits { head_bytes: 1024, ..test_limits() });
    for (bytes, status) in [(b"nonsense\r\n\r\n".to_vec(), "400"), (format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(3000)).into_bytes(), "431")] {
        let mut stream = UnixStream::connect(&running.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(&bytes).unwrap();
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stream, &mut text);
        assert!(text.starts_with(&format!("HTTP/1.1 {status} ")), "{text}");
    }
}

#[test]
fn the_runner_takes_as_many_connections_as_its_limit_and_turns_the_next_away() {
    let running = running(Limits { connections: 1, read_seconds: 5, ..test_limits() });
    let _idle = UnixStream::connect(&running.socket).unwrap();
    thread::sleep(Duration::from_millis(200));
    let reply = client::get(&running.socket, "/v1/health").unwrap();
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert_eq!(reply.header("Retry-After"), Some("5"));
    drop(_idle);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(client::get(&running.socket, "/v1/health").unwrap().status, 200, "the place is free again");
}

#[test]
fn a_socket_nobody_listens_on_is_replaced_and_one_that_is_in_use_is_left_alone() {
    let scratch = Scratch::new("bind");
    let path = scratch.path().join("sock");
    let first = bind(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o660);
    let error = bind(&path).unwrap_err();
    assert!(error.contains("is in use") && error.contains("another azrun"), "{error}");
    drop(first);
    let again = bind(&path).unwrap();
    drop(again);
}

#[test]
fn stopping_the_server_removes_the_socket_and_ends_the_loop() {
    let running = running(test_limits());
    assert!(running.socket.exists());
    running.server.stop();
    running.server.wait();
    assert!(!running.socket.exists());
    assert!(client::get(&running.socket, "/v1/health").is_err());
}

#[test]
fn a_version_is_announced_with_the_call_the_proxy_makes() {
    let running = running(test_limits());
    let dir = version_dir(&running.rig, 4, "memory_mb = 64", "", "");
    let call = Announce { site: "blog.test".to_string(), version: 4, dir, mode: crate::plan::Mode::Candidate, secrets: vec![("APP_SECRET".to_string(), "abc".to_string())] };
    let reply = client::post_json(&running.socket, "/v1/version", &call.to_json()).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json().unwrap()["version"], 4);
}
