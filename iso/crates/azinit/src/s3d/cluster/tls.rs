//! The TLS of a node's admin port, and the key exchanges of every connection between Azlin's own
//! programs ([`hybrid_provider`]; the links between the servers are [`super::net`]'s). The node makes a
//! self-signed certificate from its Ed25519 key with `rcgen`, and azctl checks that key against the
//! node's signed `nodes` row. There is no CA.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};

/// The TLS between Azlin's own programs (node to node, azctl and init to a node's admin port):
/// aws-lc-rs with only the key exchanges that hold against a quantum computer, X25519 or P-256
/// together with ML-KEM-768. Both ends are ours, so there is no older peer to be kind to: one
/// that offers only a classical exchange gets no connection. What goes over these connections is
/// customers' objects between disks and an operator's commands; somebody who records it today
/// cannot read it later. (rustls 0.23 has no hybrid with ML-KEM-1024.)
pub fn hybrid_provider() -> rustls::crypto::CryptoProvider {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    rustls::crypto::CryptoProvider {
        kx_groups: vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768],
        ..default_provider()
    }
}

/// The one protocol of these connections: the hybrid exchanges exist only in TLS 1.3.
static ONLY_TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// The certificate and key for this node, from its seed.
pub fn node_identity(
    identity: &ed25519_dalek::SigningKey,
    name: &str,
) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>), String> {
    let pkcs8 = azlin_proto::keys::ed::pkcs8_der(identity);
    let key_pair = rcgen::KeyPair::from_pkcs8_der_and_sign_algo(
        &rustls::pki_types::PrivatePkcs8KeyDer::from(pkcs8.clone()),
        &rcgen::PKCS_ED25519,
    )
    .map_err(|e| e.to_string())?;
    let mut params =
        rcgen::CertificateParams::new(vec![name.to_string()]).map_err(|e| e.to_string())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    let cert = params.self_signed(&key_pair).map_err(|e| e.to_string())?;
    Ok((
        cert.der().clone(),
        PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(pkcs8)),
    ))
}

/// Minimal DER walk to the SubjectPublicKeyInfo's Ed25519 key of an X.509 certificate. A peer's
/// certificate is network input: every step is bounds-checked (`get`), nothing panics.
pub fn ed25519_pubkey_of(cert: &[u8]) -> Option<[u8; 32]> {
    let (_, cert_body) = tlv(cert)?; // Certificate SEQUENCE
    let (_, tbs) = tlv(cert_body)?; // tbsCertificate SEQUENCE
    let mut rest = tbs;
    // optional [0] version
    if rest.first() == Some(&0xa0) {
        let (len, _) = tlv(rest)?;
        rest = rest.get(len..)?;
    }
    for _ in 0..5 {
        // serial, signature, issuer, validity, subject
        let (len, _) = tlv(rest)?;
        rest = rest.get(len..)?;
    }
    let (_, spki) = tlv(rest)?; // SubjectPublicKeyInfo SEQUENCE
    let (alg_len, alg) = tlv(spki)?;
    // AlgorithmIdentifier { OID 1.3.101.112 }
    let (_, oid) = tlv(alg)?;
    if oid != [0x2b, 0x65, 0x70] {
        return None;
    }
    let (_, bits) = tlv(spki.get(alg_len..)?)?; // BIT STRING
    if bits.len() != 33 || bits.first() != Some(&0) {
        return None;
    }
    bits.get(1..)?.try_into().ok()
}

// One DER TLV: `(total length including header, contents)`, the shared bounded reader.
pub(crate) use azlin_proto::der::tlv;

/// Who may open a TLS connection to the admin port (ENTERPRISE27 B01, OD6). Today anyone who
/// reaches it through the firewall's `admin_from`: the bearer token decides. Per-operator mutual
/// TLS is the next step: a variant with the operators' keys in signed rows, checked by a verifier of
/// client certificates in [`admin_server_config`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminClients {
    /// No client certificate asked for.
    Anyone,
}

/// The admin port's TLS: the node's own certificate (its Ed25519 identity), which azctl pins to the
/// key of the node's signed `nodes` row ([`admin_client_config`]).
/// HTTP/1.1 only, as the admin server speaks.
pub fn admin_server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    clients: AdminClients,
) -> Result<Arc<rustls::ServerConfig>, String> {
    let builder = rustls::ServerConfig::builder_with_provider(Arc::new(hybrid_provider()))
        .with_protocol_versions(ONLY_TLS13)
        .map_err(|e| e.to_string())?;
    let builder = match clients {
        AdminClients::Anyone => builder.with_no_client_auth(),
    };
    let mut cfg = builder
        .with_single_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

/// azctl's TLS to a node's admin port: it takes only a certificate that carries `key`, the
/// node's identity from its signed `nodes` row. There is no CA, so no name or chain is checked:
/// the key is the node's identity.
pub fn admin_client_config(key: [u8; 32]) -> Result<rustls::ClientConfig, String> {
    let verifier: Arc<dyn ServerCertVerifier> = Arc::new(KeyPin {
        key,
        provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    });
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(hybrid_provider()))
        .with_protocol_versions(ONLY_TLS13)
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(cfg)
}

/// What init asks of the admin port on loopback: the status of `GET /health` over the port's TLS,
/// whose certificate must carry `node_key` (the node's identity key, as azctl pins it,
/// [`admin_client_config`]). None when there is no HTTP answer. Blocking std I/O: 3 s to connect, 5 s
/// per read or write. Any status counts (a 503 "not ready" is a node that is alive); the caller
/// wants a 200 for "serving". Init's liveness probe and health poller read the admin port through
/// this: the port has spoken TLS only since b5376546, and the plain-HTTP client init had before got
/// a TLS alert from it, so init killed a healthy s3d every 2 to 3 minutes (REVIEW28 B7-1).
pub fn probe_admin_status(addr: std::net::SocketAddr, node_key: [u8; 32]) -> Option<u16> {
    use std::io::{Read, Write};
    let cfg = Arc::new(admin_client_config(node_key).ok()?);
    let conn = rustls::ClientConnection::new(cfg, ServerName::try_from("localhost").ok()?).ok()?;
    let tcp =
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)).ok()?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    tcp.set_write_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .ok()?;
    // init reads only the status line of the answer
    let mut buf = [0u8; 64];
    let mut got = 0;
    while got < 12 {
        match s.read(buf.get_mut(got..)?) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    let line = String::from_utf8_lossy(buf.get(..got)?).to_string();
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

/// [`admin_client_config`]'s verifier: the server's certificate must carry the pinned key.
#[derive(Debug)]
struct KeyPin {
    key: [u8; 32],
    /// Checks the handshake signatures (aws-lc-rs).
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for KeyPin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let key = ed25519_pubkey_of(end_entity).ok_or(Error::General(
            "the admin port's certificate has no Ed25519 key".into(),
        ))?;
        if azlin_proto::ct_eq(&key, &self.key) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::General(
                "the admin port's key is not the one in the node's nodes row".into(),
            ))
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::keys::Seed;

    /// The admin port speaks TLS with the node's own certificate, and azctl's client takes it only
    /// when it carries the key of the node's signed row: a node with another key (an address
    /// taken over, a Turso writer's redirect) never sees the admin token (ENTERPRISE27 B01).
    #[test]
    fn the_admin_port_is_tls_with_the_node_key_and_azctl_pins_that_key() {
        let (node, impostor) = (Seed::generate().identity(), Seed::generate().identity());
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let server = admin_server_config(cert, key, AdminClients::Anyone).unwrap();
        let (fake_cert, fake_key) = node_identity(&impostor, "n1").unwrap();
        let fake = admin_server_config(fake_cert, fake_key, AdminClients::Anyone).unwrap();
        let dial = |pinned: [u8; 32], server: &Arc<rustls::ServerConfig>| {
            let cfg = Arc::new(admin_client_config(pinned).unwrap());
            let name = ServerName::try_from("node.example").unwrap();
            let mut c = rustls::ClientConnection::new(cfg, name).unwrap();
            let mut s = rustls::ServerConnection::new(server.clone()).unwrap();
            handshake(&mut c, &mut s)
        };
        let pinned = node.verifying_key().to_bytes();
        assert!(dial(pinned, &server).is_ok(), "the node's own key");
        assert!(dial(pinned, &fake).is_err(), "another key at its address");
        let other = impostor.verifying_key().to_bytes();
        assert!(dial(other, &server).is_err(), "a pin of another node");
    }

    /// REVIEW28 B7-1, the contract between init and the admin port: init's probe reads s3d's
    /// `/health` over the port's TLS (the node's identity key pinned). The probe init had before
    /// sent plain HTTP, got a TLS alert, and read "no answer": init's liveness killed a healthy s3d
    /// every 2 to 3 minutes, and nothing in the repository could see it. Whoever changes the admin
    /// transport again fails this test.
    #[tokio::test]
    async fn b7_1_the_init_probe_gets_the_status_line_from_the_real_admin_tls_server() {
        crate::util::install_crypto_provider();
        let node = Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // the handle stays alive for the whole test: dropped, it stops the server
        let _waiting = crate::s3d::status::serve_waiting(listener, acceptor, 1);
        let probe = |key: [u8; 32]| async move {
            tokio::task::spawn_blocking(move || probe_admin_status(addr, key))
                .await
                .unwrap()
        };
        // a node that is still starting answers 503: alive, not serving
        assert_eq!(probe(node.verifying_key().to_bytes()).await, Some(503));
        // another identity's key is not this node: the pinned verifier refuses its certificate
        let stranger = Seed::generate().identity();
        assert_eq!(probe(stranger.verifying_key().to_bytes()).await, None);
        // what init sent before: plain HTTP gets no HTTP answer from the TLS port
        let plain = tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut s =
                std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3))
                    .unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
                .unwrap();
            let mut buf = [0u8; 64];
            let n = s.read(&mut buf).unwrap_or(0);
            String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/")
        })
        .await
        .unwrap();
        assert!(!plain, "the admin port answered plain HTTP");
        // a node that fell back to plain HTTP must not read as alive: a listener that answers
        // "200 OK" in the clear gives the TLS client nothing
        let clear = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let clear_addr = clear.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut c, _)) = clear.accept() {
                let mut buf = [0u8; 512];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
            }
        });
        let key = node.verifying_key().to_bytes();
        let answered = tokio::task::spawn_blocking(move || probe_admin_status(clear_addr, key))
            .await
            .unwrap();
        assert_eq!(answered, None, "a plain-HTTP 200 is not a live admin port");
        server.join().unwrap();
    }

    #[test]
    fn cert_carries_the_identity_key() {
        let seed = azlin_proto::keys::Seed::generate();
        let id = seed.identity();
        let (cert, _key) = node_identity(&id, "n1").unwrap();
        assert_eq!(
            ed25519_pubkey_of(&cert),
            Some(id.verifying_key().to_bytes())
        );
    }

    /// One in-memory TLS handshake between `client` and `server`: Ok when both finish.
    fn handshake(
        client: &mut rustls::ClientConnection,
        server: &mut rustls::ServerConnection,
    ) -> Result<(), rustls::Error> {
        for _ in 0..20 {
            let mut buf = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut buf).unwrap();
            }
            let mut rd = &buf[..];
            while !rd.is_empty() {
                server.read_tls(&mut rd).unwrap();
            }
            server.process_new_packets()?;
            let mut buf = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut buf).unwrap();
            }
            let mut rd = &buf[..];
            while !rd.is_empty() {
                client.read_tls(&mut rd).unwrap();
            }
            client.process_new_packets()?;
            if !client.is_handshaking() && !server.is_handshaking() {
                // TLS 1.3: the client's certificate reaches the server after the client is done
                let mut buf = Vec::new();
                while client.wants_write() {
                    client.write_tls(&mut buf).unwrap();
                }
                let mut rd = &buf[..];
                while !rd.is_empty() {
                    server.read_tls(&mut rd).unwrap();
                }
                server.process_new_packets()?;
                return Ok(());
            }
        }
        Err(rustls::Error::General("no progress".into()))
    }

    /// azctl to a node: the key exchange is a hybrid one. A client that offers only classical exchanges, or
    /// only TLS 1.2, is refused by the admin port, and our own client takes no server that knows only
    /// those, however right its key is.
    #[test]
    fn a_peer_that_knows_only_classical_key_exchanges_gets_no_connection() {
        use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
        let id = Seed::generate().identity();
        let key = id.verifying_key().to_bytes();
        let at = || ServerName::from(std::net::IpAddr::from([10, 0, 0, 1]));
        let identity = || node_identity(&id, "n1").unwrap();
        let classical = || rustls::crypto::CryptoProvider {
            kx_groups: vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1],
            ..default_provider()
        };
        let (c, k) = identity();
        let admin = admin_server_config(c, k, AdminClients::Anyone).unwrap();
        let ours = || Arc::new(admin_client_config(key).unwrap());
        let mut client = rustls::ClientConnection::new(ours(), at()).unwrap();
        let mut server = rustls::ServerConnection::new(admin.clone()).unwrap();
        handshake(&mut client, &mut server).unwrap();
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            rustls::NamedGroup::X25519MLKEM768
        );
        // a client that pins the right key and has only classical exchanges, in TLS 1.3 and in TLS 1.2
        let versions: [&[&rustls::SupportedProtocolVersion]; 2] =
            [&[&rustls::version::TLS13], &[&rustls::version::TLS12]];
        for v in versions {
            let verifier: Arc<dyn ServerCertVerifier> = Arc::new(KeyPin {
                key,
                provider: Arc::new(default_provider()),
            });
            let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(classical()))
                .with_protocol_versions(v)
                .unwrap()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth();
            let mut client = rustls::ClientConnection::new(Arc::new(cfg), at()).unwrap();
            let mut server = rustls::ServerConnection::new(admin.clone()).unwrap();
            assert!(handshake(&mut client, &mut server).is_err());
        }
        // a server with the right key that knows only classical exchanges
        let (c, k) = identity();
        let old = rustls::ServerConfig::builder_with_provider(Arc::new(classical()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![c], k)
            .unwrap();
        let mut client = rustls::ClientConnection::new(ours(), at()).unwrap();
        let mut server = rustls::ServerConnection::new(Arc::new(old)).unwrap();
        assert!(handshake(&mut client, &mut server).is_err());
    }
}
