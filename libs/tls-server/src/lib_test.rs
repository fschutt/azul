use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use azul_crypto::tls::{SECP384R1_MLKEM1024, X25519, X25519_MLKEM768};
use rustls::{pki_types::ServerName, server::Acceptor, ClientConfig, ClientConnection, Connection, StreamOwned};

use super::*;
use crate::pki;

const NOW: u64 = 1_800_000_000;

fn caps() -> Caps {
    Caps::default()
}

fn pki_of(hosts: &[&str]) -> pki::Pki {
    pki::make(hosts, pki::LONG, 1)
}

fn loaded(pki: &pki::Pki) -> Loaded {
    load(&pki.chain_pem, &pki.key_pem, &caps(), NOW).unwrap()
}

fn certificates(pki: &pki::Pki) -> Arc<Certificates> {
    let certificates = Arc::new(Certificates::new());
    certificates.set("example.test", loaded(pki));
    certificates
}

fn tls13() -> [&'static rustls::SupportedProtocolVersion; 1] {
    [&rustls::version::TLS13]
}

fn hybrid_client(pki: &pki::Pki) -> Arc<ClientConfig> {
    pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &tls13())
}

/// A client that knows the one hybrid group of X25519 and ML-KEM-768 and no other.
fn small_hybrid_client(pki: &pki::Pki) -> Arc<ClientConfig> {
    let mut provider = rustls_rustcrypto::provider();
    provider.kx_groups = vec![rustls_rustcrypto::kx_hybrid::ALL_HYBRID_KX_GROUPS[1]];
    pki::client_config(pki, provider, &tls13())
}

fn classical_client(pki: &pki::Pki) -> Arc<ClientConfig> {
    pki::client_config(pki, rustls_rustcrypto::provider(), &tls13())
}

/// A client that lists a classical group first and sends only the share of that group, and lists a hybrid group
/// after it: the kind that a server which takes the first group of the client's list serves with a classical group.
fn classical_first_client(pki: &pki::Pki) -> Arc<ClientConfig> {
    let mut provider = rustls_rustcrypto::provider();
    provider.kx_groups.push(rustls_rustcrypto::kx_hybrid::ALL_HYBRID_KX_GROUPS[1]);
    pki::client_config(pki, provider, &tls13())
}

fn name() -> ServerName<'static> {
    ServerName::try_from("example.test".to_string()).unwrap()
}

/// What one side has to say goes to the other; true when something went.
fn transfer(from: &mut Connection, to: &mut Connection) -> Result<bool, rustls::Error> {
    let mut bytes = Vec::new();
    while from.wants_write() {
        from.write_tls(&mut bytes).unwrap();
    }
    let sent = !bytes.is_empty();
    let mut rest = &bytes[..];
    while !rest.is_empty() {
        to.read_tls(&mut rest).unwrap();
        to.process_new_packets()?;
    }
    Ok(sent)
}

/// A handshake in memory, with the server chosen the way `TlsStream::accept` chooses it: by the groups in the first
/// message. The two ends, or the error one end raised.
fn handshake(client: Arc<ClientConfig>, server: TlsConfig) -> Result<(Connection, Connection), rustls::Error> {
    handshake_as(client, server, "example.test")
}

/// The same with the name the client asks for (SNI) given.
fn handshake_as(client: Arc<ClientConfig>, server: TlsConfig, host: &str) -> Result<(Connection, Connection), rustls::Error> {
    let mut client: Connection = ClientConnection::new(client, ServerName::try_from(host.to_string()).unwrap()).unwrap().into();
    let mut first = Vec::new();
    while client.wants_write() {
        client.write_tls(&mut first).unwrap();
    }
    let mut acceptor = Acceptor::default();
    let mut rest = &first[..];
    let accepted = loop {
        acceptor.read_tls(&mut rest).unwrap();
        if let Some(accepted) = acceptor.accept().map_err(|(error, _)| error)? {
            break accepted;
        }
    };
    let groups: Vec<u16> = accepted.client_hello().named_groups().unwrap_or_default().iter().map(|group| u16::from(*group)).collect();
    let server: Connection = accepted.into_connection(server.choose(&groups)).map_err(|(error, _)| error)?.into();
    finish_handshake(client, server)
}

fn finish_handshake(mut client: Connection, mut server: Connection) -> Result<(Connection, Connection), rustls::Error> {
    for _ in 0..16 {
        let a = transfer(&mut client, &mut server)?;
        let b = transfer(&mut server, &mut client)?;
        if !a && !b {
            break;
        }
    }
    assert!(!client.is_handshaking() && !server.is_handshaking(), "the handshake did not end");
    Ok((client, server))
}

fn group_of(connection: &Connection) -> u16 {
    u16::from(connection.negotiated_key_exchange_group().unwrap().name())
}

#[test]
fn load_reads_a_chain_and_a_key() {
    let pki = pki_of(&["Example.test", "www.example.test"]);
    let loaded = loaded(&pki);
    assert_eq!(loaded.chain, 2);
    assert_eq!(loaded.facts.names, vec!["example.test".to_string(), "www.example.test".to_string()]);
    assert_eq!(loaded.days_left(NOW), (pki::LONG.1 - NOW) / 86_400);
    assert_eq!(loaded.leaf_sha256, azul_crypto::compat::sha256(&pki.leaf_der));
    assert!(loaded.names_host("example.test") && !loaded.names_host("other.test"));
}

#[test]
fn days_left_is_zero_when_the_certificate_has_run_out() {
    let loaded = loaded(&pki_of(&["a.test"]));
    assert_eq!(loaded.days_left(pki::LONG.1 + 10), 0);
}

#[test]
fn load_takes_the_chain_without_the_authority() {
    let pki = pki_of(&["example.test"]);
    let text = String::from_utf8(pki.chain_pem.clone()).unwrap();
    let first = &text[..text.find("-----END CERTIFICATE-----").unwrap() + "-----END CERTIFICATE-----\n".len()];
    assert_eq!(load(first.as_bytes(), &pki.key_pem, &caps(), NOW).unwrap().chain, 1);
}

#[test]
fn load_refuses_a_certificate_that_has_run_out_or_not_begun() {
    let old = pki::make(&["a.test"], (1_577_836_800, 1_580_515_200), 1);
    let error = load(&old.chain_pem, &old.key_pem, &caps(), NOW).unwrap_err();
    assert_eq!(error.code, "certificate-expired");
    assert!(error.message.contains("ran out"), "{}", error.message);
    let new = pki::make(&["a.test"], (NOW + 10 * 86_400, NOW + 100 * 86_400), 1);
    let error = load(&new.chain_pem, &new.key_pem, &caps(), NOW).unwrap_err();
    assert_eq!(error.code, "certificate-expired");
    assert!(error.message.contains("not valid before"), "{}", error.message);
}

#[test]
fn load_takes_a_certificate_that_begins_within_a_day() {
    let fresh = pki::make(&["a.test"], (NOW + 3_600, NOW + 100 * 86_400), 1);
    load(&fresh.chain_pem, &fresh.key_pem, &caps(), NOW).unwrap();
}

#[test]
fn load_refuses_a_key_that_is_not_the_key_of_the_certificate() {
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let other = pki::make_with(&["a.test"], pki::LONG, 1, 9);
    let error = load(&one.chain_pem, &other.key_pem, &caps(), NOW).unwrap_err();
    assert_eq!(error.code, "certificate-key");
}

#[test]
fn load_refuses_a_certificate_without_a_host_name() {
    let pki = pki::make(&[], pki::LONG, 1);
    let error = load(&pki.chain_pem, &pki.key_pem, &caps(), NOW).unwrap_err();
    assert_eq!(error.code, "certificate-bad");
    assert!(error.message.contains("names no host"), "{}", error.message);
}

#[test]
fn load_refuses_what_is_not_pem_or_not_a_certificate() {
    let pki = pki_of(&["a.test"]);
    for chain in [&b""[..], b"hello", b"-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n", b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"] {
        let error = load(chain, &pki.key_pem, &caps(), NOW).unwrap_err();
        assert_eq!(error.code, "certificate-bad", "{chain:?}: {}", error.message);
    }
    for key in [&b""[..], b"hello", b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n"] {
        let error = load(&pki.chain_pem, key, &caps(), NOW).unwrap_err();
        assert_eq!(error.code, "certificate-bad", "{key:?}: {}", error.message);
    }
}

/// The usual way a PEM file is broken (`echo $KEY > key.pem`, a JSON value): its line breaks are gone. The parser quotes the line it stopped at,
/// which is then the whole key.
#[test]
fn a_key_that_lost_its_line_breaks_is_refused_without_a_byte_of_it_in_the_message() {
    let pki = pki_of(&["a.test"]);
    let key = String::from_utf8(pki.key_pem.clone()).unwrap();
    let secret: String = key.lines().nth(1).unwrap().chars().take(24).collect();
    let numbers = |text: &str| text.bytes().map(|byte| byte.to_string()).collect::<Vec<_>>().join(", ");
    let one_line = [key.replace('\n', " "), key.replace('\n', "\\n"), key.replace('\n', "").trim_end_matches('-').to_string(), key.replacen("-----\n", "----- ", 1)];
    for broken in &one_line {
        // as the key, and as the certificate (the two options were taken for each other)
        for (chain, private) in [(pki.chain_pem.as_slice(), broken.as_bytes()), (broken.as_bytes(), pki.key_pem.as_slice())] {
            let error = load(chain, private, &caps(), NOW).unwrap_err();
            assert_eq!(error.code, "certificate-bad", "{}", error.message);
            for said in [error.message.clone(), format!("{error}"), format!("{error:?}")] {
                assert!(!said.contains(&secret) && !said.contains(&numbers(&secret)), "the key is in: {said}");
                assert!(said.len() < 400, "{said}");
            }
        }
    }
    let error = load(&pki.chain_pem, one_line[0].as_bytes(), &caps(), NOW).unwrap_err();
    assert!(error.message.contains("line breaks"), "{}", error.message);
}

#[test]
fn load_caps_the_chain_and_the_key() {
    let pki = pki_of(&["a.test"]);
    let mut small = caps();
    small.chain_bytes = pki.chain_pem.len() - 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, NOW).unwrap_err();
    assert_eq!(error.code, "certificate-too-big");
    assert_eq!(error.cap, Some("chain-bytes"));
    let mut small = caps();
    small.key_bytes = pki.key_pem.len() - 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, NOW).unwrap_err();
    assert_eq!(error.cap, Some("key-bytes"));
    let mut small = caps();
    small.chain_certs = 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, NOW).unwrap_err();
    assert_eq!(error.cap, Some("chain-certs"));
}

#[test]
fn load_refuses_a_huge_file_before_it_reads_it() {
    let pki = pki_of(&["a.test"]);
    let huge = vec![b'x'; 10 * 1024 * 1024];
    assert_eq!(load(&huge, &pki.key_pem, &caps(), NOW).unwrap_err().code, "certificate-too-big");
    assert_eq!(load(&pki.chain_pem, &huge, &caps(), NOW).unwrap_err().code, "certificate-too-big");
}

#[test]
fn a_host_is_named_by_an_exact_name_or_a_wildcard_of_one_label() {
    let names = vec!["example.test".to_string(), "*.pages.test".to_string()];
    assert!(names_host(&names, "example.test"));
    assert!(names_host(&names, "a.pages.test"));
    assert!(!names_host(&names, "a.b.pages.test"), "a wildcard is one label");
    assert!(!names_host(&names, "pages.test"));
    assert!(!names_host(&names, ".pages.test"));
    assert!(!names_host(&names, "xexample.test"));
    assert!(!names_host(&names, ""));
}

#[test]
fn the_policy_words_are_the_words_of_the_config() {
    for policy in [Policy::Hybrid, Policy::PostQuantumOnly] {
        assert_eq!(Policy::from_word(policy.word()), Some(policy));
    }
    assert_eq!(Policy::from_word("classical"), None);
}

#[test]
fn a_client_that_knows_the_hybrid_group_gets_it() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let (client, server_end) = handshake(hybrid_client(&pki), Arc::clone(&server)).unwrap();
    assert_eq!(group_of(&client), SECP384R1_MLKEM1024, "the strongest group both know");
    assert_eq!(group_of(&server_end), SECP384R1_MLKEM1024);
    let (small, _) = handshake(small_hybrid_client(&pki), server).unwrap();
    assert_eq!(group_of(&small), X25519_MLKEM768, "a client that knows the smaller hybrid group only gets that one");
    assert_eq!(client.protocol_version(), Some(rustls::ProtocolVersion::TLSv1_3));
    assert_eq!(client.alpn_protocol(), Some(&b"http/1.1"[..]));
}

/// The ledger row of the trial (H0: a resumed handshake cost about as much as a full one): the server gives tickets and takes them back, for
/// a hybrid and for a classical client. A resumed handshake still does the key exchange of its group, so it saves the signature only.
#[test]
fn a_client_that_comes_back_resumes_its_session() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    for client in [hybrid_client(&pki), classical_client(&pki)] {
        let (first, first_server) = handshake(Arc::clone(&client), Arc::clone(&server)).unwrap();
        assert_eq!(first_server.handshake_kind(), Some(rustls::HandshakeKind::Full));
        let (again, again_server) = handshake(Arc::clone(&client), Arc::clone(&server)).unwrap();
        assert_eq!(again.handshake_kind(), Some(rustls::HandshakeKind::Resumed), "the client offered a ticket of the first handshake");
        assert_eq!(again_server.handshake_kind(), Some(rustls::HandshakeKind::Resumed));
        assert_eq!(group_of(&again), group_of(&first), "the resumed handshake does the key exchange of the same group");
    }
    // Another server (a restart) knows none of the sessions: the same client gets a full handshake, no error.
    let restarted = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let client = hybrid_client(&pki);
    handshake(Arc::clone(&client), Arc::clone(&server)).unwrap();
    let (_, other) = handshake(client, restarted).unwrap();
    assert_eq!(other.handshake_kind(), Some(rustls::HandshakeKind::Full));
}

#[test]
fn a_client_with_classical_groups_only_falls_back_to_one() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let (client, _server) = handshake(classical_client(&pki), server).unwrap();
    let group = group_of(&client);
    assert!(!is_post_quantum(group), "{group:#x}");
    assert_eq!(group, X25519);
}

#[test]
fn a_client_that_lists_a_hybrid_group_after_a_classical_one_still_gets_the_hybrid_group() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let (client, server_end) = handshake(classical_first_client(&pki), Arc::clone(&server)).unwrap();
    assert_eq!(group_of(&client), X25519_MLKEM768, "the client sent a classical share and listed the hybrid group");
    assert_eq!(group_of(&server_end), X25519_MLKEM768);
    assert_eq!(server_end.handshake_kind(), Some(rustls::HandshakeKind::FullWithHelloRetryRequest), "a retry asked for the hybrid share");
}

#[test]
fn a_server_with_one_config_for_both_serves_that_client_a_classical_group() {
    // Why the groups are kept apart: the TLS layer takes the first group of the client's list that it knows.
    let pki = pki_of(&["example.test"]);
    let certificates = certificates(&pki);
    let one = server_for(rustls_rustcrypto::provider_hybrid(), &certificates).unwrap();
    let client: Connection = ClientConnection::new(classical_first_client(&pki), name()).unwrap().into();
    let server: Connection = ServerConnection::new(one).unwrap().into();
    let (client, _) = finish_handshake(client, server).unwrap();
    assert_eq!(group_of(&client), X25519);
}

#[test]
fn the_first_message_is_read_once_and_a_hybrid_client_needs_no_retry() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let (_, server_end) = handshake(hybrid_client(&pki), server).unwrap();
    assert_eq!(server_end.handshake_kind(), Some(rustls::HandshakeKind::Full));
}

#[test]
fn the_post_quantum_only_policy_refuses_a_classical_client() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::PostQuantumOnly).unwrap();
    assert!(handshake(classical_client(&pki), server.clone()).is_err());
    let (client, _) = handshake(hybrid_client(&pki), server).unwrap();
    assert!(is_post_quantum(group_of(&client)));
}

#[test]
fn a_client_that_offers_tls_12_only_is_refused() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let client = pki::client_config(&pki, rustls_rustcrypto::provider(), &[&rustls::version::TLS12]);
    assert!(handshake(client, server).is_err());
}

#[test]
fn a_client_that_does_not_trust_the_authority_refuses_the_server() {
    let pki = pki_of(&["example.test"]);
    let stranger = pki::make(&["example.test"], pki::LONG, 40);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    assert!(handshake(hybrid_client(&stranger), server).is_err());
}

#[test]
fn a_slot_with_no_certificate_ends_the_handshake() {
    let pki = pki_of(&["example.test"]);
    let server = server_config(Arc::new(Certificates::new()), Policy::Hybrid).unwrap();
    assert!(handshake(hybrid_client(&pki), server).is_err());
}

#[test]
fn a_new_certificate_is_served_from_the_next_handshake_and_an_open_connection_keeps_its_own() {
    let first = pki::make_with(&["example.test"], pki::LONG, 1, 2);
    let second = pki::make_with(&["example.test"], pki::LONG, 1, 3);
    let certificates = certificates(&first);
    let config = server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let (mut old_client, mut old_server) = handshake(hybrid_client(&first), Arc::clone(&config)).unwrap();
    let seen = |client: &Connection| client.peer_certificates().unwrap()[0].as_ref().to_vec();
    assert_eq!(seen(&old_client), first.leaf_der);

    certificates.set("example.test", load(&second.chain_pem, &second.key_pem, &caps(), NOW).unwrap());

    let (new_client, _) = handshake(hybrid_client(&first), config).unwrap();
    assert_eq!(seen(&new_client), second.leaf_der, "the second handshake takes the new certificate");

    old_client.writer().write_all(b"after the switch").unwrap();
    assert!(transfer(&mut old_client, &mut old_server).unwrap());
    let mut text = [0u8; 64];
    let count = old_server.reader().read(&mut text).unwrap();
    assert_eq!(&text[..count], b"after the switch", "the connection that was open goes on");
}

#[test]
fn the_certificates_count_handshakes_by_the_kind_of_their_group_in_all_and_for_each_site() {
    let certificates = Certificates::new();
    certificates.set("a.test", loaded(&pki_of(&["a.test"])));
    certificates.set("b.test", loaded(&pki_of(&["b.test"])));
    certificates.count(Some("a.test"), Some(X25519_MLKEM768));
    certificates.count(Some("a.test"), Some(X25519));
    certificates.count(Some("b.test"), Some(X25519));
    certificates.count(Some("nope.test"), Some(X25519));
    certificates.count(None, None);
    assert_eq!(certificates.handshakes_total(), (1, 4));
    assert_eq!(certificates.handshakes("a.test"), (1, 1));
    assert_eq!(certificates.handshakes("b.test"), (0, 1));
    assert_eq!(certificates.handshakes("nope.test"), (0, 0), "a name that is no site is counted in the total only");
    certificates.remove("a.test");
    assert_eq!(certificates.handshakes("a.test"), (0, 0), "a site that is gone has no count");
    assert_eq!(certificates.hosts(), vec!["b.test".to_string()]);
}

#[test]
fn every_site_gets_its_own_certificate_by_the_name_the_client_asks_for() {
    let (a, b) = (pki_of(&["a.test"]), pki_of(&["example.test"]));
    let certificates = Arc::new(Certificates::new());
    certificates.set("a.test", loaded(&a));
    certificates.set("example.test", loaded(&b));
    let server = server_config(certificates, Policy::Hybrid).unwrap();
    let seen = |client: &Connection| client.peer_certificates().unwrap()[0].as_ref().to_vec();
    let (for_a, _) = handshake_as(hybrid_client(&a), Arc::clone(&server), "a.test").unwrap();
    assert_eq!(seen(&for_a), a.leaf_der);
    let (for_b, _) = handshake_as(hybrid_client(&b), server, "example.test").unwrap();
    assert_eq!(seen(&for_b), b.leaf_der);
}

#[test]
fn a_name_that_is_no_site_gets_no_certificate_and_no_handshake() {
    let (a, other) = (pki_of(&["a.test"]), pki_of(&["example.test"]));
    let certificates = Arc::new(Certificates::new());
    certificates.set("a.test", loaded(&a));
    let server = server_config(certificates, Policy::Hybrid).unwrap();
    assert!(handshake_as(hybrid_client(&other), Arc::clone(&server), "example.test").is_err(), "a name that is not in the table");
    assert!(handshake_as(hybrid_client(&a), server, "A.TEST.evil.test").is_err(), "a name that only looks like one");
}

#[test]
fn a_certificate_is_never_served_for_a_host_it_does_not_name() {
    // The table says b.test, the certificate names a.test: the handshake for b.test ends, whatever the table holds.
    let a = pki_of(&["a.test"]);
    let certificates = Arc::new(Certificates::new());
    certificates.set("b.test", loaded(&a));
    let server = server_config(certificates, Policy::Hybrid).unwrap();
    assert!(handshake_as(hybrid_client(&a), Arc::clone(&server), "b.test").is_err());
    assert!(handshake_as(hybrid_client(&a), server, "a.test").is_err(), "and a.test is no entry of the table");
}

#[test]
fn a_wildcard_certificate_serves_the_sites_it_covers_each_under_its_own_name() {
    let wild = pki_of(&["*.pages.test"]);
    let certificates = Arc::new(Certificates::new());
    certificates.set("shop.pages.test", loaded(&wild));
    certificates.set("blog.pages.test", loaded(&wild));
    certificates.set("a.b.pages.test", loaded(&wild));
    let server = server_config(certificates, Policy::Hybrid).unwrap();
    assert!(handshake_as(hybrid_client(&wild), Arc::clone(&server), "shop.pages.test").is_ok());
    assert!(handshake_as(hybrid_client(&wild), Arc::clone(&server), "blog.pages.test").is_ok());
    assert!(handshake_as(hybrid_client(&wild), server, "a.b.pages.test").is_err(), "a wildcard covers one label");
}

/// What [`serve_once`] gives: the address, the certificates and the thread.
type Served = (std::net::SocketAddr, Arc<Certificates>, thread::JoinHandle<std::io::Result<(Option<u16>, String)>>);

/// A server that answers one connection on a socket: it reads the head, writes `reply`, and says goodbye. The
/// address, and the thread that returns the group of the handshake and what was read.
fn serve_once(pki: &pki::Pki, policy: Policy, reply: &'static str) -> Served {
    let certificates = certificates(pki);
    let config = server_config(Arc::clone(&certificates), policy).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = {
        let certificates = Arc::clone(&certificates);
        thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = TlsStream::accept(&config, &certificates, sock, deadline)?;
            let mut head = Vec::new();
            let mut chunk = [0u8; 256];
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read_by(&mut chunk, deadline)?;
                if count == 0 {
                    break;
                }
                head.extend_from_slice(&chunk[..count]);
            }
            stream.write_all(reply.as_bytes())?;
            stream.flush()?;
            stream.finish();
            Ok((stream.group(), String::from_utf8_lossy(&head).into_owned()))
        })
    };
    (addr, certificates, handle)
}

fn fetch(addr: std::net::SocketAddr, config: Arc<ClientConfig>) -> std::io::Result<String> {
    let sock = TcpStream::connect(addr)?;
    sock.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut stream = StreamOwned::new(ClientConnection::new(config, name()).unwrap(), sock);
    stream.write_all(b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n")?;
    let mut text = String::new();
    match stream.read_to_string(&mut text) {
        Ok(_) => {}
        // The server closed the socket after its closing message; what came before is the answer.
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && !text.is_empty() => {}
        Err(error) => return Err(error),
    }
    Ok(text)
}

#[test]
fn a_stream_over_a_socket_serves_one_request_and_counts_the_handshake() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::Hybrid, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
    let answer = fetch(addr, hybrid_client(&pki)).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK") && answer.ends_with("hi"), "{answer:?}");
    let (group, head) = handle.join().unwrap().unwrap();
    assert_eq!(group, Some(SECP384R1_MLKEM1024));
    assert!(head.starts_with("GET / HTTP/1.1"), "{head:?}");
    assert_eq!(certificates.handshakes("example.test"), (1, 0));
}

#[test]
fn a_classical_client_over_a_socket_is_counted_as_classical() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::Hybrid, "HTTP/1.1 204 No Content\r\n\r\n");
    let answer = fetch(addr, classical_client(&pki)).unwrap();
    assert!(answer.starts_with("HTTP/1.1 204"), "{answer:?}");
    assert_eq!(handle.join().unwrap().unwrap().0, Some(X25519));
    assert_eq!(certificates.handshakes("example.test"), (0, 1));
}

#[test]
fn a_client_that_lists_a_hybrid_group_after_a_classical_one_gets_it_over_a_socket() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::Hybrid, "HTTP/1.1 204 No Content\r\n\r\n");
    fetch(addr, classical_first_client(&pki)).unwrap();
    assert_eq!(handle.join().unwrap().unwrap().0, Some(X25519_MLKEM768));
    assert_eq!(certificates.handshakes("example.test"), (1, 0));
}

#[test]
fn the_post_quantum_only_policy_refuses_a_classical_client_over_a_socket_with_an_alert() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::PostQuantumOnly, "HTTP/1.1 204 No Content\r\n\r\n");
    assert!(fetch(addr, classical_client(&pki)).is_err());
    assert!(handle.join().unwrap().is_err());
    assert_eq!(certificates.handshakes_total(), (0, 0), "a refused handshake is not counted");
}

#[test]
fn a_client_that_says_nothing_is_given_up_at_the_deadline() {
    let pki = pki_of(&["example.test"]);
    let config = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (sock, _) = listener.accept().unwrap();
    let started = Instant::now();
    let error = TlsStream::accept(&config, &Certificates::new(), sock, Instant::now() + Duration::from_millis(300)).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(silent);
}

#[test]
fn a_client_that_drips_bytes_cannot_hold_the_handshake_past_the_deadline() {
    let pki = pki_of(&["example.test"]);
    let config = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut dripper = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (sock, _) = listener.accept().unwrap();
    let writer = thread::spawn(move || {
        // The beginning of a handshake record that never ends: one byte every 100 ms.
        for byte in [0x16u8, 0x03, 0x01, 0x40, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00] {
            if dripper.write_all(&[byte]).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
    let started = Instant::now();
    let error = TlsStream::accept(&config, &Certificates::new(), sock, Instant::now() + Duration::from_millis(700)).err().unwrap();
    assert!(matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::InvalidData), "{error}");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    writer.join().unwrap();
}

#[test]
fn text_that_is_not_tls_is_refused_at_once() {
    let pki = pki_of(&["example.test"]);
    let config = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut plain = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (sock, _) = listener.accept().unwrap();
    plain.write_all(b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").unwrap();
    let error = TlsStream::accept(&config, &Certificates::new(), sock, Instant::now() + Duration::from_secs(5)).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn a_certificate_for_an_address_is_taken_and_one_for_nothing_is_not() {
    let pki = pki_of(&["192.0.2.7", "2001:db8::1", "a.test"]);
    let loaded = loaded(&pki);
    assert_eq!(loaded.facts.names, vec!["a.test".to_string()], "an address is no DNS name");
    assert_eq!(loaded.facts.addresses, vec!["192.0.2.7".parse::<std::net::IpAddr>().unwrap(), "2001:db8::1".parse().unwrap()]);
    self::loaded(&pki_of(&["192.0.2.7"]));
}

#[test]
fn the_only_certificate_is_served_to_a_client_that_names_nothing() {
    let pki = pki_of(&["192.0.2.7", "example.test"]);
    let certificates = Arc::new(Certificates::new());
    let server = server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    assert!(handshake_as(hybrid_client(&pki), Arc::clone(&server), "192.0.2.7").is_err(), "no certificate yet");
    certificates.set_only(loaded(&pki));
    // An address is not sent as a name: the server sees none.
    let (_, server_end) = handshake_as(hybrid_client(&pki), Arc::clone(&server), "192.0.2.7").unwrap();
    let Connection::Server(server_end) = server_end else { panic!("the server end") };
    assert_eq!(server_end.server_name(), None);
    handshake_as(hybrid_client(&pki), Arc::clone(&server), "example.test").unwrap();
    // A name the certificate does not have: the client refuses it.
    assert!(handshake_as(hybrid_client(&pki), server, "other.test").is_err());
}

#[test]
fn a_table_without_an_only_certificate_serves_none_to_a_client_that_names_nothing() {
    let pki = pki_of(&["192.0.2.7", "example.test"]);
    let server = server_config(certificates(&pki), Policy::Hybrid).unwrap();
    assert!(handshake_as(hybrid_client(&pki), server, "192.0.2.7").is_err());
}

/// A client that takes a few bytes at a time moves every single write along, so only the end of them all stops it.
#[test]
fn an_answer_ends_at_its_deadline_when_the_client_takes_it_in_drops() {
    let pki = pki_of(&["example.test"]);
    let certificates = certificates(&pki);
    let config = server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let answer = vec![b'x'; 24 * 1024 * 1024];
    for tls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = hybrid_client(&pki);
        let reader = thread::spawn(move || {
            let mut sock = TcpStream::connect(addr).unwrap();
            if tls {
                let mut conn = ClientConnection::new(client, name()).unwrap();
                while conn.is_handshaking() {
                    conn.complete_io(&mut sock).unwrap();
                }
            }
            let mut drop_of_it = [0u8; 64 * 1024];
            while matches!(sock.read(&mut drop_of_it), Ok(count) if count > 0) {
                thread::sleep(Duration::from_millis(20));
            }
        });
        let (sock, _) = listener.accept().unwrap();
        let mut wire = if tls { Wire::Tls(Box::new(TlsStream::accept(&config, &certificates, sock, Instant::now() + Duration::from_secs(20)).unwrap())) } else { Wire::Plain(sock) };
        let started = Instant::now();
        let error = wire.write_all_by(&answer, Duration::from_secs(20), started + Duration::from_millis(1500)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "tls {tls}: {error}");
        assert!(started.elapsed() < Duration::from_secs(6), "tls {tls}: {:?}", started.elapsed());
        drop(wire);
        reader.join().unwrap();
    }
}
