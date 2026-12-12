//! The key exchange memory of the mail connections: the STARTTLS of direct delivery and of a
//! relay builds its configuration anew for each mail, and the settings carry the memory that
//! survives it. A relay that knows `X25519MLKEM768` only sends a `HelloRetryRequest` to the first
//! mail; the next mails of the same settings start with that group.

use std::time::Duration;

use azul_core::tls_testing::{serve_tls_group_only_with, Protocol, TestCa};

use super::*;
use crate::tls::TlsMemory;

const X25519_MLKEM768: u16 = 0x11EC;

/// What a relay reports: its port, what it saw of each connection, the group of each handshake,
/// and whether each needed a retry.
type RelayView = (
    u16,
    std::sync::mpsc::Receiver<Result<String, String>>,
    std::sync::mpsc::Receiver<u16>,
    std::sync::mpsc::Receiver<bool>,
);

/// A relay that knows `X25519MLKEM768` only.
fn relay(ca: &TestCa) -> RelayView {
    serve_tls_group_only_with(ca.server_for_loopback(), X25519_MLKEM768, Protocol::SmtpStartTls)
}

/// One mail through the relay at `port` with `settings`; the configuration is built for it, as
/// the sending path does for each mail.
fn mail_through(settings: &SendSettings, port: u16) {
    let from = "ada@example.org";
    let config = micromail_config(settings, from, Some(("127.0.0.1", port))).expect("config");
    let _ = micromail::Mailer::new(config).send_raw(
        from,
        &[String::from("ben@example.net")],
        b"Subject: x\r\n\r\nhi\r\n",
    );
}

fn settings_trusting(ca: &TestCa) -> SendSettings {
    SendSettings {
        tls: TlsPolicy::Required,
        trusted_roots: Some(vec![ca.cert_pem.clone()]),
        ..SendSettings::default()
    }
}

fn next<T>(channel: &std::sync::mpsc::Receiver<T>) -> T {
    channel.recv_timeout(Duration::from_secs(30)).expect("the relay reports")
}

#[test]
fn the_second_mail_of_the_same_settings_starts_with_the_group_the_first_one_ended_with() {
    let ca = TestCa::new("azul test root mail memory");
    let (port, seen, group, retried) = relay(&ca);
    let settings = settings_trusting(&ca);
    for round in 0..3 {
        mail_through(&settings, port);
        assert_eq!(next(&seen).as_deref(), Ok("starttls"), "round {round}");
        assert_eq!(next(&group), X25519_MLKEM768, "round {round}");
        assert_eq!(next(&retried), round == 0, "round {round}");
    }
    assert_eq!(settings.tls_memory.hosts(), 1);
}

#[test]
fn a_copy_of_the_settings_shares_the_memory_and_another_account_has_its_own() {
    let ca = TestCa::new("azul test root mail memory copy");
    let (port, _seen, group, retried) = relay(&ca);
    let settings = settings_trusting(&ca);
    mail_through(&settings, port);
    assert_eq!(next(&group), X25519_MLKEM768);
    assert!(next(&retried), "the first mail pays the retry");
    // The caller loads the settings anew for each mail and hands the same memory in.
    let again = SendSettings {
        tls_memory: settings.tls_memory.clone(),
        ..settings_trusting(&ca)
    };
    mail_through(&again, port);
    assert_eq!(next(&group), X25519_MLKEM768);
    assert!(!next(&retried), "the same memory remembers");
    // Settings of another account start without it.
    let other = settings_trusting(&ca);
    mail_through(&other, port);
    assert_eq!(next(&group), X25519_MLKEM768);
    assert!(next(&retried), "another memory knows nothing of the host");
}

#[test]
fn the_memory_never_skips_the_check_of_the_roots_of_the_next_mail() {
    // A host that was reached under one root set is refused under another: the memory holds the
    // group and no session, and every connection is verified in full.
    let trusted = TestCa::new("azul test root mail memory trusted");
    let (port, seen, _group, _retried) = relay(&trusted);
    let settings = settings_trusting(&trusted);
    mail_through(&settings, port);
    assert_eq!(next(&seen).as_deref(), Ok("starttls"));
    let distrusting = SendSettings {
        tls_memory: settings.tls_memory.clone(),
        trusted_roots: Some(vec![TestCa::new("azul test root mail memory other").cert_pem]),
        ..settings_trusting(&trusted)
    };
    mail_through(&distrusting, port);
    assert!(next(&seen).is_err(), "the handshake fails: the relay's root is not trusted");
}

#[test]
fn the_memory_is_a_cache_that_makes_no_two_settings_differ() {
    let a = SendSettings::default();
    let b = SendSettings::default();
    assert_eq!(a, b);
    assert_eq!(TlsMemory::new(), TlsMemory::default());
    assert_eq!(a.tls_memory.hosts(), 0);
}

#[test]
fn the_memory_is_never_saved() {
    let json = serde_json::to_string(&SendSettings::default()).expect("serializes");
    assert!(!json.contains("tls_memory"), "{json}");
    let read = SendSettings::from_read(Ok(br#"{"direct_port": 2525}"#.to_vec()));
    assert_eq!(read.tls_memory.hosts(), 0);
}
