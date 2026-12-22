//! The authority of a run: a client that trusts it reaches the door under the name it asked for, and no other client does.

use std::{
    io::{Read, Write},
    sync::Arc,
};

use rustls::{
    pki_types::{pem::PemObject, CertificateDer, ServerName},
    ClientConfig, ClientConnection, RootCertStore, ServerConnection,
};

use super::*;

/// The clock of a TLS client cannot be set here: the certificates are made for now.
fn now() -> u64 {
    crate::unix_now()
}

fn client(trusted: &RunCa, host: &str) -> ClientConnection {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(trusted.pem().as_bytes()).unwrap()).unwrap();
    let config = ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider_hybrid())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
    ClientConnection::new(Arc::new(config), ServerName::try_from(host.to_string()).unwrap()).unwrap()
}

/// Both sides in memory, until each has nothing more to say.
fn shake(client: &mut ClientConnection, server: &mut ServerConnection) -> Result<(), rustls::Error> {
    for _ in 0..10 {
        let mut bytes = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut bytes).unwrap();
        }
        let mut from = bytes.as_slice();
        while !from.is_empty() {
            server.read_tls(&mut from).unwrap();
            server.process_new_packets()?;
        }
        let mut bytes = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut bytes).unwrap();
        }
        let mut from = bytes.as_slice();
        while !from.is_empty() {
            client.read_tls(&mut from).unwrap();
            client.process_new_packets()?;
        }
        if !client.is_handshaking() && !server.is_handshaking() {
            return Ok(());
        }
    }
    Err(rustls::Error::General("it does not end".to_string()))
}

#[test]
fn a_guest_that_trusts_the_run_reaches_the_door_under_the_name_it_asked_for() {
    let ca = RunCa::new("azci run abc-defg-hij", now(), 3600).unwrap();
    for host in ["api.github.com", "Registry.NPMJS.org", "a_b.example"] {
        let (mut client, mut server) = (client(&ca, host), ServerConnection::new(ca.server(host).unwrap()).unwrap());
        shake(&mut client, &mut server).unwrap_or_else(|why| panic!("{host}: {why}"));
        client.writer().write_all(b"hello").unwrap();
        let mut bytes = Vec::new();
        client.write_tls(&mut bytes).unwrap();
        server.read_tls(&mut bytes.as_slice()).unwrap();
        server.process_new_packets().unwrap();
        let mut said = [0u8; 5];
        server.reader().read_exact(&mut said).unwrap();
        assert_eq!(&said, b"hello");
    }
}

#[test]
fn another_name_another_run_and_an_ended_run_are_refused() {
    let (ca, other) = (RunCa::new("one", now(), 3600).unwrap(), RunCa::new("two", now(), 3600).unwrap());
    let mut server = ServerConnection::new(ca.server("api.github.com").unwrap()).unwrap();
    assert!(shake(&mut client(&ca, "github.com"), &mut server).is_err(), "the certificate is for one name");
    let mut server = ServerConnection::new(other.server("api.github.com").unwrap()).unwrap();
    assert!(shake(&mut client(&ca, "api.github.com"), &mut server).is_err(), "each run has an authority of its own");
    let ended = RunCa::new("ended", now() - 7200, 3600).unwrap();
    let mut server = ServerConnection::new(ended.server("api.github.com").unwrap()).unwrap();
    assert!(shake(&mut client(&ended, "api.github.com"), &mut server).is_err(), "it ends with the run");
}

#[test]
fn only_the_name_of_a_host_gets_a_certificate_and_the_keys_are_shown_nowhere() {
    let ca = RunCa::new("a\nb", now(), 60).unwrap();
    for host in ["", "127.0.0.1", "a b", "a\r\nb", "*.example", "a..b", "-a.example", "[::1]", &"a".repeat(64), &format!("{}.example", "a.".repeat(130))] {
        assert!(ca.server(host).is_err(), "{host:?}");
    }
    let shown = format!("{ca:?}");
    assert!(shown.starts_with("RunCa { subject: \"ab\"") && !shown.contains("key"), "{shown}");
    assert!(!ca.pem().contains("PRIVATE"));
}

#[test]
fn a_time_is_written_as_a_certificate_wants_it() {
    assert_eq!(time(0), [&[0x17, 13][..], b"700101000000Z"].concat());
    assert_eq!(time(1_798_675_199), [&[0x17, 13][..], b"261230235959Z"].concat());
    assert_eq!(time(1_709_164_800), [&[0x17, 13][..], b"240229000000Z"].concat());
    assert_eq!(time(2_524_608_000), [&[0x18, 15][..], b"20500101000000Z"].concat());
}
