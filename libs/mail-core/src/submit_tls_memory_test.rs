//! The key exchange memory of signed-in submission. lettre builds its own rustls configuration and
//! takes no session store, so the account's `TlsMemory` keeps the lettre parameters of each
//! outgoing server. A server that knows `X25519MLKEM768` only sends a `HelloRetryRequest` to the
//! first send; the next sends of the same memory start with that group.

use std::{cell::Cell, sync::mpsc::Receiver, time::Duration};

use azul_core::tls_testing::{serve_tls_group_only_with, Protocol, Seen, TestCa};
use lettre::transport::smtp::client::TlsParameters;

use super::{install_crypto_provider, submit, submit_remembering, SubmitSecurity, SubmitTarget};
use crate::{
    account::{AuthKind, Secret},
    tls::{TlsMemory, TLS_MEMORY_HOSTS},
};

const X25519_MLKEM768: u16 = 0x11EC;

/// An outgoing server that knows `X25519MLKEM768` only: its port, what it saw of each connection,
/// the group of each handshake, and whether each needed a retry.
struct Server {
    port: u16,
    seen: Receiver<Seen>,
    group: Receiver<u16>,
    retried: Receiver<bool>,
}

fn server(ca: &TestCa, security: SubmitSecurity) -> Server {
    let protocol = match security {
        SubmitSecurity::ImplicitTls => Protocol::Greeting("220 test ESMTP\r\n"),
        _ => Protocol::SmtpStartTls,
    };
    let (port, seen, group, retried) =
        serve_tls_group_only_with(ca.server_for_loopback(), X25519_MLKEM768, protocol);
    Server {
        port,
        seen,
        group,
        retried,
    }
}

fn target(port: u16, security: SubmitSecurity, roots: &[&TestCa]) -> SubmitTarget {
    SubmitTarget {
        host: String::from("127.0.0.1"),
        port,
        security,
        username: String::from("ada"),
        auth: AuthKind::Password,
        secret: Secret::new(String::from("secret-that-must-not-leave")),
        helo: String::from("example.org"),
        extra_ca_file: None,
        trusted_roots: Some(roots.iter().map(|ca| ca.cert_pem.clone()).collect()),
    }
}

fn send(target: &SubmitTarget, memory: &TlsMemory) {
    let recipients = [String::from("ben@example.net")];
    // The server ends the conversation after the handshake: the send fails, and that is not what
    // is checked here.
    let _ = submit_remembering(target, memory, "ada@example.org", &recipients, b"x\r\n");
}

fn next<T>(channel: &Receiver<T>) -> T {
    channel
        .recv_timeout(Duration::from_secs(30))
        .expect("the server reports")
}

#[test]
fn the_second_send_of_the_same_memory_starts_with_the_group_the_first_one_ended_with() {
    for security in [SubmitSecurity::StartTls, SubmitSecurity::ImplicitTls] {
        let ca = TestCa::new("azul test root submit memory");
        let server = server(&ca, security);
        let target = target(server.port, security, &[&ca]);
        let memory = TlsMemory::new();
        for round in 0..3 {
            send(&target, &memory);
            assert_eq!(next(&server.group), X25519_MLKEM768, "{security:?} round {round}");
            assert_eq!(next(&server.retried), round == 0, "{security:?} round {round}");
        }
    }
}

#[test]
fn a_send_without_a_memory_and_another_memory_pay_the_retry_each_time() {
    let ca = TestCa::new("azul test root submit memory none");
    let server = server(&ca, SubmitSecurity::StartTls);
    let target = target(server.port, SubmitSecurity::StartTls, &[&ca]);
    let _ = submit(&target, "ada@example.org", &[String::from("ben@example.net")], b"x\r\n");
    assert!(next(&server.retried), "no memory: the retry");
    send(&target, &TlsMemory::new());
    assert!(next(&server.retried), "another memory knows nothing of the host");
    let memory = TlsMemory::new();
    send(&target, &memory);
    assert!(next(&server.retried));
    // A copy shares the memory.
    send(&target, &memory.clone());
    assert!(!next(&server.retried), "a copy of a memory remembers");
}

#[test]
fn other_roots_get_new_parameters_and_the_server_is_checked_against_them() {
    let ours = TestCa::new("azul test root submit memory ours");
    let other = TestCa::new("azul test root submit memory other");
    let server = server(&ours, SubmitSecurity::StartTls);
    let memory = TlsMemory::new();
    send(&target(server.port, SubmitSecurity::StartTls, &[&ours]), &memory);
    assert_eq!(next(&server.seen).as_deref(), Ok("starttls"));
    // The user distrusted the root: the next send is refused at the handshake, whatever the
    // memory holds.
    send(&target(server.port, SubmitSecurity::StartTls, &[&other]), &memory);
    assert!(next(&server.seen).is_err(), "the root of the server is not trusted any more");
    // And trusted again: the parameters are made anew, and the connection works.
    send(&target(server.port, SubmitSecurity::StartTls, &[&ours]), &memory);
    assert_eq!(next(&server.seen).as_deref(), Ok("starttls"));
}

fn parameters(host: &str) -> Result<TlsParameters, String> {
    install_crypto_provider();
    TlsParameters::builder(host.to_string())
        .build_rustls()
        .map_err(|e| e.to_string())
}

#[test]
fn the_parameters_of_a_server_are_made_once_for_the_same_roots() {
    let memory = TlsMemory::new();
    let made = Cell::new(0_u32);
    let counter = &made;
    let build = || {
        move || {
            counter.set(counter.get() + 1);
            parameters("mail.example")
        }
    };
    let roots = vec![String::from("a")];
    let host = "mail.example";
    memory
        .submission_parameters(host, Some(&roots), None, build())
        .expect("made");
    memory
        .submission_parameters(host, Some(&roots), None, build())
        .expect("kept");
    assert_eq!(made.get(), 1);
    // Other roots, another extra certificate, no roots at all: each is a new set.
    memory.submission_parameters(host, None, None, build()).expect("made");
    memory
        .submission_parameters(host, None, Some(b"pem"), build())
        .expect("made");
    assert_eq!(made.get(), 3);
    // One entry per server: the older parameters of the same server are gone.
    assert_eq!(memory.submission_hosts(), 1);
    memory.submission_parameters(host, None, None, build()).expect("made");
    assert_eq!(made.get(), 4);
}

#[test]
fn a_failing_build_is_not_kept() {
    let memory = TlsMemory::new();
    let refused =
        memory.submission_parameters("mail.example", None, None, || Err(String::from("no")));
    assert_eq!(refused.err().as_deref(), Some("no"));
    assert_eq!(memory.submission_hosts(), 0);
}

#[test]
fn the_memory_of_the_outgoing_servers_is_bounded_and_forgets_the_oldest() {
    let memory = TlsMemory::new();
    let made = Cell::new(0_u32);
    for n in 0..=TLS_MEMORY_HOSTS {
        let host = format!("mail{n}.example");
        memory
            .submission_parameters(&host, None, None, || {
                made.set(made.get() + 1);
                parameters(&host)
            })
            .expect("made");
    }
    assert_eq!(memory.submission_hosts(), TLS_MEMORY_HOSTS);
    let before = made.get();
    // The newest is kept, the oldest is made anew.
    let newest = format!("mail{TLS_MEMORY_HOSTS}.example");
    memory
        .submission_parameters(&newest, None, None, || {
            made.set(made.get() + 1);
            parameters(&newest)
        })
        .expect("kept");
    assert_eq!(made.get(), before);
    memory
        .submission_parameters("mail0.example", None, None, || {
            made.set(made.get() + 1);
            parameters("mail0.example")
        })
        .expect("made");
    assert_eq!(made.get(), before + 1);
}
