//! The client's hello (`x-azlin-client`) is read, noted and held against the minimum: an app
//! below it gets `426 client_too_old` with what to reach; a caller without one (a webhook, a
//! page, an operator's tool) is no app and gets its answer.

use super::*;
use crate::tests::{captured_logs, ready, service};
use azlin_contract::{AppName, ClientHello, SemVer, CLIENT_HEADER, CONTRACT_VERSION};

fn health(hello: Option<&str>) -> Request {
    Request {
        method: "GET".into(),
        path: "/health".into(),
        query: None,
        headers: hello
            .map(|h| vec![(CLIENT_HEADER.to_string(), h.to_string())])
            .unwrap_or_default(),
        body: Vec::new(),
        client_ip: Some("192.0.2.7".into()),
    }
}

fn current() -> String {
    ClientHello::new(
        AppName::parse("azdrive").unwrap(),
        SemVer::parse("0.3.0").unwrap(),
    )
    .header_value()
}

#[test]
fn a_request_reads_its_hello() {
    assert_eq!(health(None).client_hello(), None);
    let read = health(Some(&current())).client_hello().unwrap().unwrap();
    assert_eq!(read.app.as_str(), "azdrive");
    assert_eq!(read.contract, CONTRACT_VERSION);
    assert!(health(Some("AzDrive/0.2")).client_hello().unwrap().is_err());
}

#[test]
fn a_hello_below_the_minimum_answers_426_and_says_what_to_reach() {
    let older = format!(
        "azdrive/0.3.0; contract={}",
        azlin_contract::MIN_CONTRACT - 1
    );
    for hello in ["azdrive/0.1", "AzDrive/0.2", older.as_str()] {
        let r = ready(service(false).handle(health(Some(hello)), 1_792_540_800));
        assert_eq!(r.status, 426, "{hello}");
        let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(body["error"], "client_too_old", "{hello}: {body}");
        assert_eq!(body["min_contract"], azlin_contract::MIN_CONTRACT, "{body}");
        assert!(
            body["message"].as_str().is_some_and(|m| !m.is_empty()),
            "{body}"
        );
    }
}

#[test]
fn no_hello_this_contract_s_and_a_newer_one_are_answered() {
    let newer = format!("azdrive/9.0.0; contract={}", CONTRACT_VERSION + 1);
    for hello in [None, Some(current().as_str()), Some(newer.as_str())] {
        let r = ready(service(false).handle(health(hello), 1_792_540_800));
        assert_eq!(r.status, 200, "{hello:?}");
    }
}

#[test]
fn only_a_hello_of_another_contract_or_an_unreadable_one_is_noted() {
    assert_eq!(
        hello_note(&health(None)),
        None,
        "not every caller is an app (webhooks, pages)"
    );
    assert_eq!(hello_note(&health(Some(&current()))), None);
    let old = format!("azdrive/0.0.1; contract={}", CONTRACT_VERSION + 7);
    let note = hello_note(&health(Some(&old))).unwrap();
    assert!(
        note.contains(&old) && note.contains(&CONTRACT_VERSION.to_string()),
        "{note}"
    );
    let garbled = hello_note(&health(Some("AzDrive/0.2\u{7}"))).unwrap();
    assert!(garbled.contains("unreadable"), "{garbled}");
    assert!(
        !garbled.contains('\u{7}'),
        "no control characters reach the log: {garbled}"
    );
    let long = "x".repeat(500);
    assert!(
        hello_note(&health(Some(&long))).unwrap().len() < 200,
        "the note stays short"
    );
    // No address of the client, ever.
    for note in [note, garbled] {
        assert!(!note.contains("192.0.2.7"), "{note}");
    }
}

#[test]
fn the_router_writes_the_note_to_the_log() {
    let logs = captured_logs();
    let odd = format!("azmail/9.9.9; contract={}", CONTRACT_VERSION + 11);
    let _ = ready(service(false).handle(health(Some(&odd)), 1_792_540_800));
    let lines = logs.lock().unwrap_or_else(|p| p.into_inner());
    assert!(lines.iter().any(|l| l.contains(&odd)), "{lines:?}");
}

/// The pick-up's poll and the new drive's first refresh come from one address seconds apart
/// (the app does not wait, decision 7): the token Worker keeps no request logs that could put
/// them side by side. Workers Logs and Logpush are off for every environment.
#[test]
fn the_token_worker_keeps_no_request_logs() {
    let toml = include_str!("../../../../azworker/token/wrangler.toml");
    let lines: Vec<&str> = toml
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .collect();
    let first_table = lines
        .iter()
        .position(|l| l.starts_with('['))
        .unwrap_or(lines.len());
    assert!(
        lines[..first_table].contains(&"logpush = false"),
        "logpush is a top-level key"
    );
    let observability = lines
        .iter()
        .position(|l| *l == "[observability]")
        .expect("[observability]");
    let table_end = lines[observability + 1..]
        .iter()
        .position(|l| l.starts_with('['))
        .map_or(lines.len(), |n| observability + 1 + n);
    assert!(lines[observability + 1..table_end].contains(&"enabled = false"));
    // no environment turns either back on
    assert!(!toml.contains("logpush = true") && !toml.contains("enabled = true"));
}

/// ARCH27 RF10: the token server's log leaves the machine (the Worker's console). Every line
/// goes through the scrubber: a bearer, a token in a URL, a customer's address and e-mail are
/// gone, and the rest of the line stays.
#[test]
fn rf10_the_token_servers_log_goes_through_the_scrubber() {
    let logs = captured_logs();
    let marker = "rf10-log-marker";
    log_err(&format!(
        "{marker}: libsql://db.example.net?authToken=eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJl from 84.23.4.5 for a.b@example.org; sent Bearer s3cr3t-t0k3n-rf10"
    ));
    let lines = logs.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let line = lines
        .iter()
        .find(|l| l.contains(marker))
        .expect("the line is logged");
    for secret in [
        "c2lnbmF0dXJl",
        "84.23.4.5",
        "a.b@example.org",
        "s3cr3t-t0k3n-rf10",
    ] {
        assert!(!line.contains(secret), "{secret} in {line}");
    }
    assert!(line.contains("db.example.net"), "{line}");
}

/// ARCH27 K11 (provider serde errors): an answer of the wrong shape was logged with serde's
/// message, which quotes the value - a client secret, a payer's name. The error names what was
/// expected, never the value.
#[test]
fn k11_a_providers_answer_of_the_wrong_shape_is_named_without_its_values() {
    #[derive(Debug, serde::Deserialize)]
    #[allow(dead_code)]
    struct Session {
        amount: u64,
    }
    let secret = "pi_3Qk11_secret_neverlogged";
    let e = serde_json::from_value::<Session>(serde_json::json!({ "amount": secret }))
        .map_err(crate::providers::AdapterError::answer)
        .expect_err("the wrong shape");
    let shown = format!("{e} {e:?}");
    assert!(!shown.contains(secret), "{shown}");
    assert!(shown.contains("expected u64"), "{shown}");
    let w = serde_json::from_slice::<Session>(format!("{{\"amount\":\"{secret}\"}}").as_bytes())
        .map_err(crate::providers::WebhookError::malformed)
        .expect_err("the wrong shape");
    assert!(!format!("{w} {w:?}").contains(secret), "{w}");
}
