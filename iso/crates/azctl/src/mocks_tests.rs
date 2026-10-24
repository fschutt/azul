//! The watcher's helpers of the local stack: the test webhook records what the watcher sends and
//! answers as Discord, a plain webhook and healthchecks.io answer; the tick's arguments.

use serde_json::Value;

use super::*;

#[test]
fn the_test_webhook_records_what_the_watcher_sends_and_answers_as_the_services_do() {
    let dir = tempfile::tempdir().unwrap();
    let h = Hooks::new(dir.path().join("hooks.jsonl"));
    assert_eq!(h.handle("POST", "/discord/local", br#"{"content":"n1 is down"}"#).0, 204, "Discord without ?wait");
    assert_eq!(h.handle("POST", "/hook/local", b"plain words").0, 200);
    assert_eq!(h.handle("GET", "/ping/local", b"").0, 200);
    assert_eq!(h.handle("POST", "/ping/local/fail", b"").0, 200);
    assert_eq!(h.handle("GET", "/elsewhere", b"").0, 404);
    assert_eq!(h.handle("PUT", "/hook/local", b"").0, 404);
    let (status, kind, body) = h.handle("GET", "/_received", b"");
    assert_eq!((status, kind), (200, "application/json"));
    let got: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!(got[0]["method"], "POST");
    assert_eq!(got[0]["path"], "/discord/local");
    assert_eq!(got[0]["json"]["content"], "n1 is down");
    assert_eq!(got[1]["text"], "plain words", "a body that is no JSON is kept as text");
    assert_eq!(got[2]["method"], "GET");
    assert!(got[2]["json"].is_null(), "no body");
    assert!(got[0]["at"].as_f64().unwrap_or_default() > 1.0e9, "a time in seconds");
    assert_eq!(h.handle("DELETE", "/_received", b"").0, 204);
    let (_, _, body) = h.handle("GET", "/_received", b"");
    assert_eq!(serde_json::from_slice::<Vec<Value>>(&body).unwrap().len(), 0, "forgotten");
}

#[test]
fn the_ticks_arguments_read_and_a_tick_needs_an_address_and_a_pause() {
    let words = |a: &[&str]| a.iter().map(|s| (*s).to_string()).collect::<Vec<String>>();
    let (url, every) = tick_args(&words(&["--url", "http://127.0.0.1:8783/__scheduled", "--every", "300"])).unwrap();
    assert_eq!(url, "http://127.0.0.1:8783/__scheduled");
    assert_eq!(every, std::time::Duration::from_secs(300));
    assert!(tick_args(&words(&["--every", "5"])).is_err(), "no address");
    assert!(tick_args(&words(&["--url", "http://x", "--every", "0"])).is_err(), "no pause");
    assert!(tick_args(&words(&["--url", "http://x", "--every", "soon"])).is_err());
    assert!(tick_args(&words(&["--url", "http://x", "--now"])).is_err());
}
