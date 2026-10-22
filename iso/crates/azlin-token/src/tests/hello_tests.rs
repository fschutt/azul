//! The client's hello (`x-azlin-client`) is read and noted, never enforced yet: an app that
//! sends none, an unreadable one or another contract's still gets its answer.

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
fn every_hello_is_answered_while_none_is_enforced() {
    let old = format!("azdrive/0.0.1; contract={}", CONTRACT_VERSION.saturating_sub(1));
    for hello in [None, Some("AzDrive/0.2"), Some(old.as_str()), Some(current().as_str())] {
        let r = ready(service(false).handle(health(hello), 1_792_540_800));
        assert_eq!(r.status, 200, "{hello:?}");
    }
}

#[test]
fn only_a_hello_of_another_contract_or_an_unreadable_one_is_noted() {
    assert_eq!(hello_note(&health(None)), None, "not every caller is an app (webhooks, pages)");
    assert_eq!(hello_note(&health(Some(&current()))), None);
    let old = format!("azdrive/0.0.1; contract={}", CONTRACT_VERSION + 7);
    let note = hello_note(&health(Some(&old))).unwrap();
    assert!(note.contains(&old) && note.contains(&CONTRACT_VERSION.to_string()), "{note}");
    let garbled = hello_note(&health(Some("AzDrive/0.2\u{7}"))).unwrap();
    assert!(garbled.contains("unreadable"), "{garbled}");
    assert!(!garbled.contains('\u{7}'), "no control characters reach the log: {garbled}");
    let long = "x".repeat(500);
    assert!(hello_note(&health(Some(&long))).unwrap().len() < 200, "the note stays short");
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
