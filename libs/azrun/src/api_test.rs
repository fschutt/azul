use std::{io::Cursor, sync::Arc, thread, time::Duration};

use super::*;
use crate::limits::Limits;
use crate::testkit::{rig, runner, test_limits, version_dir};

fn call(runner: &Arc<Runner>, method: &str, target: &str, body: &str) -> (u16, String) {
    let request = Request { method: method.to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: vec![("Content-Length".to_string(), body.len().to_string())] };
    let mut out = Vec::new();
    handle(runner, &request, &mut Cursor::new(body.as_bytes().to_vec()), &mut out);
    let text = String::from_utf8(out).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (head.split_whitespace().nth(1).unwrap().parse().unwrap(), body.trim_end().to_string())
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn announce_body(dir: &std::path::Path, version: u64, mode: &str) -> String {
    json!({ "site": "blog.test", "version": version, "dir": dir.display().to_string(), "mode": mode, "secrets": { "APP_SECRET": "s3cret-value" } }).to_string()
}

#[test]
fn the_calls_announce_switch_restart_and_stop_a_version_and_report_its_state() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let (status, text) = call(&runner, "GET", "/v1/health", "");
    assert_eq!((status, json(&text)["ok"].as_bool()), (200, Some(true)), "{text}");
    let dir = version_dir(&rig, 1, "memory_mb = 64", "", "");
    let (status, text) = call(&runner, "POST", "/v1/version", &announce_body(&dir, 1, "candidate"));
    assert_eq!(status, 200, "{text}");
    assert_eq!((json(&text)["version"].as_u64(), json(&text)["mode"].as_str()), (Some(1), Some("candidate")));
    runner.lookup("blog.test", Some(1)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    let (status, text) = call(&runner, "POST", "/v1/switch", r#"{"site":"blog.test","version":1}"#);
    assert_eq!(status, 200, "{text}");
    let (status, text) = call(&runner, "GET", "/v1/state?site=blog.test", "");
    assert_eq!(status, 200);
    assert_eq!((json(&text)["sites"]["blog.test"]["live"].as_u64(), json(&text)["sites"]["blog.test"]["versions"][0]["state"].as_str()), (Some(1), Some("ready")), "{text}");
    let (status, text) = call(&runner, "GET", "/v1/logs?site=blog.test&lines=5", "");
    assert!(status == 200 && text.contains("v1 is live"), "{text}");
    let (status, _) = call(&runner, "POST", "/v1/restart", r#"{"site":"blog.test","version":1}"#);
    assert_eq!(status, 200);
    let (status, text) = call(&runner, "POST", "/v1/stop", r#"{"site":"blog.test","version":1}"#);
    assert_eq!((status, json(&text)["state"].as_str()), (200, Some("stopping")), "{text}");
    thread::sleep(Duration::from_millis(100));
    runner.shutdown();
}

#[test]
fn a_call_that_cannot_be_done_answers_json_with_a_sentence_and_the_right_status() {
    let rig = rig(Limits { call_bytes: 1024, ..test_limits() });
    let runner = runner(&rig);
    let dir = version_dir(&rig, 1, "memory_mb = 64", "", "");
    for (method, target, body, status, words) in [
        ("GET", "/v1/unknown", "", 404, "is no call of azrun"),
        ("GET", "/v1/version", "", 405, "called with POST"),
        ("POST", "/v1/state", "", 405, "called with GET"),
        ("POST", "/v1/version", "not json", 400, "not JSON"),
        ("POST", "/v1/version", r#"{"site":"Blog.Test","version":1,"dir":"/a"}"#, 400, "lower-case"),
        ("POST", "/v1/switch", r#"{"site":"blog.test"}"#, 400, "needs \"version\""),
        ("POST", "/v1/switch", r#"{"site":"blog.test","version":1}"#, 404, "is not announced"),
        ("GET", "/v1/logs", "", 400, "?site=HOST"),
        ("GET", "/v1/logs?site=blog.test&lines=x", "", 400, "lines is a number"),
        ("GET", "/v1/state?site=blog.test", "", 404, "is not announced"),
    ] {
        let (got, text) = call(&runner, method, target, body);
        assert_eq!(got, status, "{method} {target}: {text}");
        assert!(json(&text)["error"].as_str().unwrap().contains(words), "{method} {target}: {text}");
    }
    let without_secret = json!({ "site": "blog.test", "version": 1, "dir": dir.display().to_string() }).to_string();
    let (status, text) = call(&runner, "POST", "/v1/version", &without_secret);
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("azproxy set --site blog.test --secret APP_SECRET --network NAME"), "{text}");
    let (status, text) = call(&runner, "POST", "/v1/version", &"x".repeat(2000));
    assert_eq!(status, 413, "{text}");
    assert!(text.contains("at most 1 KiB"), "{text}");
    let chunked = Request { method: "POST".to_string(), target: "/v1/version".to_string(), version: "HTTP/1.1".to_string(), headers: vec![("Transfer-Encoding".to_string(), "chunked".to_string())] };
    let mut out = Vec::new();
    handle(&runner, &chunked, &mut Cursor::new(Vec::new()), &mut out);
    assert!(String::from_utf8(out).unwrap().starts_with("HTTP/1.1 411"), "a call has its length in Content-Length");
    runner.shutdown();
}

#[test]
fn the_number_of_lines_of_a_log_is_kept_between_one_and_a_thousand() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let dir = version_dir(&rig, 1, "memory_mb = 64", "", "");
    call(&runner, "POST", "/v1/version", &announce_body(&dir, 1, "candidate"));
    let (status, text) = call(&runner, "GET", "/v1/logs?site=blog.test&lines=0", "");
    assert_eq!(status, 200);
    assert_eq!(text.lines().count(), 1, "{text}");
    let (status, _) = call(&runner, "GET", "/v1/logs?site=blog.test&lines=99999", "");
    assert_eq!(status, 200);
    runner.shutdown();
}

#[test]
fn the_runner_says_whether_a_folder_of_a_site_that_is_not_announced_holds_files() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let ask = |site: &str, folder: &str| call(&runner, "GET", &format!("/v1/has-files?site={site}&folder={folder}"), "");
    assert_eq!(json(&ask("blog.test", "uploads").1)["files"], false);
    let folder = crate::mounts::live_folder(&runner.context().home, "blog.test", "uploads", 1, false);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.png"), "x").unwrap();
    assert_eq!(json(&ask("blog.test", "uploads").1)["files"], true);
    for (site, folder) in [("..", "uploads"), ("blog.test", ".."), ("blog.test", "a/b"), ("", "uploads"), ("blog.test", "")] {
        assert_eq!(ask(site, folder).0, 400, "{site} {folder}");
    }
    assert_eq!(call(&runner, "GET", "/v1/has-files?site=blog.test", "").0, 400);
    runner.shutdown();
}
