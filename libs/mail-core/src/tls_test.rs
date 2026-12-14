//! The key exchange memory of the mail connections. The configurations of the IMAP sync and of
//! STARTTLS are built anew for each connection; the memory they are handed survives them. The
//! server is a loopback stand-in that knows `X25519MLKEM768` only, so a client that starts with
//! another group is sent a `HelloRetryRequest`, and the server says whether it needed one.

use std::io::Read;
use std::net::TcpStream;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use azul_core::tls_testing::{serve_tls_classical_only_with, serve_tls_group_only_with, Protocol, TestCa};
use rustls::pki_types::ServerName;

use super::*;

const X25519_MLKEM768: u16 = 0x11EC;

/// A server with an IMAP greeting that knows one group: its port and what it reports.
fn server(ca: &TestCa) -> (u16, Receiver<u16>, Receiver<bool>) {
    let (port, _seen, group, retried) = serve_tls_group_only_with(
        ca.server_for_loopback(),
        X25519_MLKEM768,
        Protocol::Greeting("* OK ready\r\n"),
    );
    (port, group, retried)
}

/// One connection with `config`: the handshake and the greeting.
fn connect(config: Arc<rustls::ClientConfig>, port: u16) -> Result<(), String> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let name = ServerName::try_from("127.0.0.1").map_err(|e| e.to_string())?;
    let connection = rustls::ClientConnection::new(config, name).map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let mut greeting = [0_u8; 32];
    let read = tls.read(&mut greeting).map_err(|e| e.to_string())?;
    if greeting[..read].starts_with(b"* OK") {
        Ok(())
    } else {
        Err(String::from("no greeting"))
    }
}

fn roots_of(ca: &TestCa) -> Vec<String> {
    vec![ca.cert_pem.clone()]
}

fn retried(channel: &Receiver<bool>) -> bool {
    channel.recv_timeout(Duration::from_secs(30)).expect("the server reports")
}

#[test]
fn a_configuration_built_for_each_connection_forgets_the_group_without_a_memory() {
    let ca = TestCa::new("azul test root mail tls plain");
    let (port, group, retry) = server(&ca);
    for round in 0..3 {
        let config = client_config(Some(&roots_of(&ca)), None).expect("config");
        connect(config, port).expect("the handshake and the greeting");
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert!(retried(&retry), "no memory: every connection pays, round {round}");
    }
}

#[test]
fn a_memory_handed_to_each_configuration_remembers_the_group_for_the_next_one() {
    let ca = TestCa::new("azul test root mail tls memory");
    let (port, group, retry) = server(&ca);
    let memory = TlsMemory::new();
    assert_eq!(memory.hosts(), 0);
    for round in 0..3 {
        let config = client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &memory).expect("config");
        connect(config, port).expect("the handshake and the greeting");
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert_eq!(retried(&retry), round == 0, "only the first pays, round {round}");
    }
    assert_eq!(memory.hosts(), 1);
    // A copy shares it; another memory starts empty.
    let copy = memory.clone();
    connect(client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &copy).expect("config"), port)
        .expect("connects");
    assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
    assert!(!retried(&retry), "a copy shares the memory");
    connect(
        client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &TlsMemory::new()).expect("config"),
        port,
    )
    .expect("connects");
    assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
    assert!(retried(&retry), "another memory knows nothing of the host");
}

#[test]
fn the_memory_holds_no_session_so_the_roots_of_every_connection_are_checked() {
    // The host was reached under a trusted root; the next configuration, with the same memory,
    // does not trust it (the user distrusted the root): the handshake fails, no session resumes.
    let ca = TestCa::new("azul test root mail tls trusted");
    let (port, _group, _retry) = server(&ca);
    let memory = TlsMemory::new();
    let trusting = client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &memory).expect("config");
    connect(trusting, port).expect("the first connection is trusted");
    let other = TestCa::new("azul test root mail tls other");
    let distrusting =
        client_config_remembering("127.0.0.1", Some(&roots_of(&other)), None, &memory).expect("config");
    assert!(connect(distrusting, port).is_err(), "the relay's root is not trusted any more");
}

#[test]
fn the_memory_forgets_a_host_after_its_lifetime() {
    let ca = TestCa::new("azul test root mail tls lifetime");
    let (port, group, retry) = server(&ca);
    let memory = TlsMemory::with_lifetime(Duration::ZERO);
    for round in 0..2 {
        let config = client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &memory).expect("config");
        connect(config, port).expect("the handshake and the greeting");
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
        assert!(retried(&retry), "a lifetime that is over remembers nothing, round {round}");
    }
}

#[test]
fn a_memory_is_a_cache_that_equals_every_other_and_prints_no_session() {
    assert_eq!(TlsMemory::new(), TlsMemory::default());
    let text = format!("{:?}", TlsMemory::new());
    assert!(text.starts_with("TlsMemory"), "{text}");
    assert!(!text.contains("tickets"), "{text}");
}

#[test]
fn a_server_without_hybrid_groups_is_refused_by_the_configuration() {
    let ca = TestCa::new("azul test root mail tls classical");
    let (port, seen) = serve_tls_classical_only_with(
        ca.server_for_loopback(),
        Protocol::Greeting("* OK ready\r\n"),
    );
    let config = client_config(Some(&roots_of(&ca)), None).expect("config");
    let refused = connect(config, port).expect_err("a host with no hybrid group is refused");
    assert!(refused.to_ascii_lowercase().contains("alert"), "the server's handshake failure: {refused}");
    assert!(seen.recv().expect("seen").is_err(), "the server saw no greeting go out");
}

/// [`connect`] with the error as the stream gave it.
fn connect_io(config: Arc<rustls::ClientConfig>, port: u16) -> Result<(), std::io::Error> {
    let tcp = TcpStream::connect(("127.0.0.1", port))?;
    let name = ServerName::try_from("127.0.0.1").expect("a server name");
    let connection = rustls::ClientConnection::new(config, name).expect("a connection");
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let mut greeting = [0_u8; 32];
    let read = tls.read(&mut greeting)?;
    assert!(greeting[..read].starts_with(b"* OK"), "the greeting");
    Ok(())
}

#[test]
fn a_refused_connection_is_told_with_the_host_the_groups_and_the_setting() {
    let ca = TestCa::new("azul test root mail tls refusal text");
    let (port, seen) = serve_tls_classical_only_with(
        ca.server_for_loopback(),
        Protocol::Greeting("* OK ready\r\n"),
    );
    let memory = TlsMemory::new();
    let config = client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &memory).expect("config");
    let refused = connect_io(config, port).expect_err("a host with no hybrid group is refused");
    let refusal = refusal_of(&memory, "127.0.0.1", &refused).expect("the refusal");
    assert_eq!(refusal.peer, "127.0.0.1");
    let words = describe_error(&memory, "127.0.0.1", &refused);
    for needed in ["tls-no-post-quantum-group", "127.0.0.1", "SecP384r1MLKEM1024", "X25519MLKEM768", azlin_tls::SETTING] {
        assert!(words.contains(needed), "{needed}: {words}");
    }
    assert!(seen.recv().expect("seen").is_err(), "the server saw no greeting go out");
}

#[test]
fn a_new_memory_names_the_preset_servers_without_a_hybrid_group_and_no_other_host() {
    let memory = TlsMemory::new();
    let now = azlin_tls::unix_now();
    for host in ["outlook.office365.com", "imap.mail.me.com"] {
        assert!(!memory.tls().is_strict_for(host, now), "{host} is named");
    }
    // The outgoing servers cannot be named (signed-in submission takes no classical group for one
    // host), and neither can a host the account has not got, nor every host.
    for host in ["imap.gmail.com", "smtp.office365.com", "smtp.mail.me.com", "127.0.0.1", ANY_HOST] {
        assert!(memory.tls().is_strict_for(host, now), "{host} is not named");
    }
    assert_eq!(memory.tls().allowances().len(), 2);
}

#[test]
fn a_host_the_policy_names_is_reached_with_a_classical_group_and_another_host_is_not() {
    let ca = TestCa::new("azul test root mail tls allowed");
    let (port, seen) = serve_tls_classical_only_with(
        ca.server_for_loopback(),
        Protocol::Greeting("* OK ready\r\n"),
    );
    let policy = azlin_tls::ClientTls::strict()
        .allowing("127.0.0.1", "the test server has no hybrid group", "the test", azlin_tls::unix_now())
        .expect("an allowance");
    let memory = TlsMemory::new().with_policy(policy);
    let config = client_config_remembering("127.0.0.1", Some(&roots_of(&ca)), None, &memory).expect("config");
    connect_io(config, port).expect("a host the policy names is reached");
    assert!(seen.recv().expect("seen").is_ok());
    // The allowance is for that host: the server of another name, and a server not known before the
    // connection, are offered the hybrid groups only.
    assert!(memory.tls().is_strict_for("other.example", azlin_tls::unix_now()));
    assert!(memory.tls().is_strict_for(ANY_HOST, azlin_tls::unix_now()));
}
