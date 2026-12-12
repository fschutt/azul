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

fn limits() -> Limits {
    Limits::default()
}

fn pki_of(hosts: &[&str]) -> pki::Pki {
    pki::make(hosts, pki::LONG, 1)
}

fn loaded(pki: &pki::Pki) -> Loaded {
    load(&pki.chain_pem, &pki.key_pem, &limits(), Policy::Hybrid, NOW).unwrap()
}

fn certificates(pki: &pki::Pki) -> Arc<Certificates> {
    let certificates = Arc::new(Certificates::new());
    certificates.set(loaded(pki));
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
    let mut client: Connection = ClientConnection::new(client, name()).unwrap().into();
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
    assert_eq!(load(first.as_bytes(), &pki.key_pem, &limits(), Policy::Hybrid, NOW).unwrap().chain, 1);
}

#[test]
fn load_refuses_a_certificate_that_has_run_out_or_not_begun() {
    let old = pki::make(&["a.test"], (1_577_836_800, 1_580_515_200), 1);
    let error = load(&old.chain_pem, &old.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (65, "certificate-expired"));
    assert!(error.message.contains("ran out"), "{}", error.message);
    let new = pki::make(&["a.test"], (NOW + 10 * 86_400, NOW + 100 * 86_400), 1);
    let error = load(&new.chain_pem, &new.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!(error.code, "certificate-expired");
    assert!(error.message.contains("not valid before"), "{}", error.message);
}

#[test]
fn load_takes_a_certificate_that_begins_within_a_day() {
    let fresh = pki::make(&["a.test"], (NOW + 3_600, NOW + 100 * 86_400), 1);
    load(&fresh.chain_pem, &fresh.key_pem, &limits(), Policy::Hybrid, NOW).unwrap();
}

#[test]
fn load_refuses_a_key_that_is_not_the_key_of_the_certificate() {
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let other = pki::make_with(&["a.test"], pki::LONG, 1, 9);
    let error = load(&one.chain_pem, &other.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (65, "certificate-key"));
}

#[test]
fn load_refuses_a_certificate_without_a_host_name() {
    let pki = pki::make(&[], pki::LONG, 1);
    let error = load(&pki.chain_pem, &pki.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!(error.code, "certificate-bad");
    assert!(error.message.contains("names no host"), "{}", error.message);
}

#[test]
fn load_refuses_what_is_not_pem_or_not_a_certificate() {
    let pki = pki_of(&["a.test"]);
    for chain in [&b""[..], b"hello", b"-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n", b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"] {
        let error = load(chain, &pki.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (65, "certificate-bad"), "{chain:?}: {}", error.message);
    }
    for key in [&b""[..], b"hello", b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n"] {
        let error = load(&pki.chain_pem, key, &limits(), Policy::Hybrid, NOW).unwrap_err();
        assert_eq!(error.exit, 65, "{key:?}: {}", error.message);
    }
}

#[test]
fn load_caps_the_chain_and_the_key() {
    let pki = pki_of(&["a.test"]);
    let mut small = limits();
    small.chain_bytes = pki.chain_pem.len() - 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, Policy::Hybrid, NOW).unwrap_err();
    assert_eq!(error.code, "certificate-too-big");
    assert!(error.message.contains("chain-bytes"), "{}", error.message);
    let mut small = limits();
    small.key_bytes = pki.key_pem.len() - 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, Policy::Hybrid, NOW).unwrap_err();
    assert!(error.message.contains("key-bytes"), "{}", error.message);
    let mut small = limits();
    small.chain_certs = 1;
    let error = load(&pki.chain_pem, &pki.key_pem, &small, Policy::Hybrid, NOW).unwrap_err();
    assert!(error.message.contains("chain-certs"), "{}", error.message);
}

#[test]
fn load_refuses_a_huge_file_before_it_reads_it() {
    let pki = pki_of(&["a.test"]);
    let huge = vec![b'x'; 10 * 1024 * 1024];
    assert_eq!(load(&huge, &pki.key_pem, &limits(), Policy::Hybrid, NOW).unwrap_err().code, "certificate-too-big");
    assert_eq!(load(&pki.chain_pem, &huge, &limits(), Policy::Hybrid, NOW).unwrap_err().code, "certificate-too-big");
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

    certificates.set(load(&second.chain_pem, &second.key_pem, &limits(), Policy::Hybrid, NOW).unwrap());

    let (new_client, _) = handshake(hybrid_client(&first), config).unwrap();
    assert_eq!(seen(&new_client), second.leaf_der, "the second handshake takes the new certificate");

    old_client.writer().write_all(b"after the switch").unwrap();
    assert!(transfer(&mut old_client, &mut old_server).unwrap());
    let mut text = [0u8; 64];
    let count = old_server.reader().read(&mut text).unwrap();
    assert_eq!(&text[..count], b"after the switch", "the connection that was open goes on");
}

#[test]
fn the_certificates_count_handshakes_by_the_kind_of_their_group() {
    let certificates = Certificates::new();
    certificates.count(Some(X25519_MLKEM768));
    certificates.count(Some(X25519));
    certificates.count(Some(X25519));
    certificates.count(None);
    assert_eq!(certificates.handshakes(), (1, 3));
}

/// A server that answers one connection on a socket: it reads the head, writes `reply`, and says goodbye. The
/// address, and the thread that returns the group of the handshake and what was read.
fn serve_once(pki: &pki::Pki, policy: Policy, reply: &'static str) -> (std::net::SocketAddr, Arc<Certificates>, thread::JoinHandle<std::io::Result<(Option<u16>, String)>>) {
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
    stream.write_all(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n")?;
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
    assert_eq!(certificates.handshakes(), (1, 0));
}

#[test]
fn a_classical_client_over_a_socket_is_counted_as_classical() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::Hybrid, "HTTP/1.1 204 No Content\r\n\r\n");
    let answer = fetch(addr, classical_client(&pki)).unwrap();
    assert!(answer.starts_with("HTTP/1.1 204"), "{answer:?}");
    assert_eq!(handle.join().unwrap().unwrap().0, Some(X25519));
    assert_eq!(certificates.handshakes(), (0, 1));
}

#[test]
fn a_client_that_lists_a_hybrid_group_after_a_classical_one_gets_it_over_a_socket() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::Hybrid, "HTTP/1.1 204 No Content\r\n\r\n");
    fetch(addr, classical_first_client(&pki)).unwrap();
    assert_eq!(handle.join().unwrap().unwrap().0, Some(X25519_MLKEM768));
    assert_eq!(certificates.handshakes(), (1, 0));
}

#[test]
fn the_post_quantum_only_policy_refuses_a_classical_client_over_a_socket_with_an_alert() {
    let pki = pki_of(&["example.test"]);
    let (addr, certificates, handle) = serve_once(&pki, Policy::PostQuantumOnly, "HTTP/1.1 204 No Content\r\n\r\n");
    assert!(fetch(addr, classical_client(&pki)).is_err());
    assert!(handle.join().unwrap().is_err());
    assert_eq!(certificates.handshakes(), (0, 0), "a refused handshake is not counted");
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
    plain.write_all(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n").unwrap();
    let error = TlsStream::accept(&config, &Certificates::new(), sock, Instant::now() + Duration::from_secs(5)).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}
