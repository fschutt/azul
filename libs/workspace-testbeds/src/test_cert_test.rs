//! The test certificates: what they look like, and that a TLS stack takes them as it should: a client
//! that trusts the authority accepts the server certificate for the names it was made for, and a client
//! that trusts nobody, or asks for another name, refuses it.

use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, ServerConfig, ServerConnection, StreamOwned};

use super::*;

/// One exchange over a TLS connection on the loopback: the client asks for `name` and says hello, the
/// server answers. The text of the error when the handshake or the exchange fails.
fn talk(server: Arc<ServerConfig>, client: Arc<ClientConfig>, name: ServerName<'static>) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let handle = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
        let connection = ServerConnection::new(server).map_err(|e| e.to_string())?;
        let mut tls = StreamOwned::new(connection, tcp);
        let mut hello = [0u8; 5];
        tls.read_exact(&mut hello).map_err(|e| e.to_string())?;
        tls.write_all(b"pong").and_then(|()| tls.flush()).map_err(|e| e.to_string())?;
        Ok::<String, String>(String::from_utf8_lossy(&hello).into_owned())
    });
    let tcp = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let connection = ClientConnection::new(client, name).map_err(|e| e.to_string())?;
    let mut tls = StreamOwned::new(connection, tcp);
    let answer = tls
        .write_all(b"hello")
        .and_then(|()| tls.flush())
        .and_then(|()| {
            let mut pong = [0u8; 4];
            tls.read_exact(&mut pong).map(|()| pong)
        })
        .map(|pong| String::from_utf8_lossy(&pong).into_owned())
        .map_err(|e| e.to_string());
    drop(tls);
    let heard = handle.join().map_err(|_| "the server thread panicked".to_string())?;
    answer.and_then(|pong| heard.map(|hello| format!("{hello}/{pong}")))
}

#[test]
fn a_client_that_trusts_the_authority_takes_the_certificate_for_its_names_and_no_other_client_does() {
    let pki = TestPki::new(&["127.0.0.1", "localhost"]).expect("a pair of certificates");
    let server = pki.server_config().expect("the server takes its key and certificate");
    let trusting = pki.client_config().expect("the client takes the authority");
    let loopback = ServerName::from(IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(talk(server.clone(), trusting.clone(), loopback).as_deref(), Ok("hello/pong"), "the address is a name of the certificate");
    let word = ServerName::try_from("localhost").expect("a name");
    assert_eq!(talk(server.clone(), trusting.clone(), word).as_deref(), Ok("hello/pong"), "the word is a name of the certificate");
    let other = ServerName::try_from("example.org").expect("a name");
    let refused = talk(server.clone(), trusting, other).expect_err("a name the certificate was not made for");
    assert!(refused.to_lowercase().contains("certificate") || refused.to_lowercase().contains("name"), "{refused}");
    let nobody = client_config_trusting_nobody().expect("a client");
    let refused = talk(server, nobody, ServerName::from(IpAddr::V4(Ipv4Addr::LOCALHOST))).expect_err("an authority nobody trusts");
    assert!(refused.to_lowercase().contains("certificate") || refused.to_lowercase().contains("issuer"), "{refused}");
}

#[test]
fn the_files_are_pem_with_two_different_certificates_and_the_debug_hides_the_key() {
    let pki = TestPki::new(&["127.0.0.1"]).expect("a pair of certificates");
    for (text, der) in [(&pki.ca_pem, &pki.ca_der), (&pki.leaf_pem, &pki.leaf_der)] {
        assert!(text.starts_with("-----BEGIN CERTIFICATE-----\n") && text.ends_with("-----END CERTIFICATE-----\n"));
        assert!(text.lines().all(|l| l.len() <= 64 || l.starts_with("-----")), "the lines are wrapped at 64 columns");
        assert_eq!(der[0], 0x30, "a DER sequence");
    }
    assert_ne!(pki.ca_der, pki.leaf_der);
    let shown = format!("{pki:?}");
    assert!(shown.contains("***"), "{shown}");
    assert_eq!(der_length(5), vec![5]);
    assert_eq!(der_length(0x80), vec![0x81, 0x80]);
    assert_eq!(der_length(0x1234), vec![0x82, 0x12, 0x34]);
}
