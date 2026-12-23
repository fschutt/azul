//! Mutual TLS between the nodes. Each node makes a self-signed certificate from its Ed25519 key
//! with `rcgen`, and both sides check the peer's public key against the block's `nodes` rows with
//! a custom verifier. There is no CA. A node that dials a peer takes only the key of the node at
//! the address it dialed.

use std::sync::{Arc, RwLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};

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

/// The peers allowed right now (updated on every control poll): every node of the block, the host
/// of its `cluster_addr` and its key.
#[derive(Debug, Default)]
pub struct Pins {
    /// (node id, host of an address it answers at as [`addr_host`] prints it, Ed25519 key); a
    /// node on the vSwitch has two entries. An empty host (tests) passes only inbound. The
    /// verifier checks keys against it, and the RPC handler finds the calling node by its key.
    nodes: RwLock<Vec<(u64, String, [u8; 32])>>,
}

impl Pins {
    /// Nodes without addresses (tests): they pass inbound only.
    pub fn set(&self, keys: Vec<(u64, [u8; 32])>) {
        let nodes = keys
            .into_iter()
            .map(|(id, k)| (id, String::new(), k))
            .collect();
        *self.nodes.write().unwrap_or_else(|p| p.into_inner()) = nodes;
    }
    /// Every node of the block: its id, its `cluster_addr` and its key.
    pub fn set_nodes(&self, nodes: Vec<(u64, String, [u8; 32])>) {
        let nodes = nodes
            .into_iter()
            .map(|(id, addr, k)| (id, addr_host(&addr), k))
            .collect();
        *self.nodes.write().unwrap_or_else(|p| p.into_inner()) = nodes;
    }
    /// An inbound peer: any node of the block.
    pub fn allows(&self, key: &[u8; 32]) -> bool {
        let nodes = self.nodes.read().unwrap_or_else(|p| p.into_inner());
        nodes.iter().any(|(_, _, k)| k == key)
    }
    /// A peer this node dialed at `host`: the node of the block at that host, with its own key.
    /// Not another node's key, which a compromised node holds and could answer with from an
    /// address it took over.
    pub fn allows_at(&self, host: &str, key: &[u8; 32]) -> bool {
        let nodes = self.nodes.read().unwrap_or_else(|p| p.into_inner());
        nodes
            .iter()
            .any(|(_, h, k)| k == key && !h.is_empty() && h == host)
    }
    /// The node whose key `key` is. None for a stranger, and for a key that two node rows share:
    /// then nobody can tell which of them calls.
    pub fn node_of(&self, key: &[u8; 32]) -> Option<u64> {
        let nodes = self.nodes.read().unwrap_or_else(|p| p.into_inner());
        let mut ids = nodes
            .iter()
            .filter(|(_, _, k)| k == key)
            .map(|(id, _, _)| *id);
        let first = ids.next()?;
        ids.all(|id| id == first).then_some(first)
    }
}

/// The host of a `cluster_addr` (`host:port`, `[v6]:port`): an IP as `IpAddr` prints it, a name in
/// lower case, so the address a client dials and the one a `nodes` row names compare.
pub fn addr_host(addr: &str) -> String {
    let addr = addr.trim();
    let host = match addr.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr),
    };
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// The host a client dialed, as [`addr_host`] prints it.
fn dialed_host(name: &ServerName<'_>) -> Option<String> {
    match name {
        ServerName::DnsName(d) => Some(d.as_ref().to_ascii_lowercase()),
        ServerName::IpAddress(ip) => Some(std::net::IpAddr::from(*ip).to_string()),
        _ => None,
    }
}

/// rustls's verifier on both sides of the cluster TLS: it checks keys against [`Pins`] instead of
/// a certificate chain.
#[derive(Debug)]
pub struct PinnedVerifier {
    /// The keys and addresses allowed now.
    pub pins: Arc<Pins>,
    /// Checks the handshake signatures (aws-lc-rs).
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinnedVerifier {
    pub fn new(pins: Arc<Pins>) -> Arc<Self> {
        Arc::new(PinnedVerifier {
            pins,
            provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        })
    }

    fn check(&self, end_entity: &CertificateDer<'_>) -> Result<(), Error> {
        let key = ed25519_pubkey_of(end_entity)
            .ok_or(Error::General("peer certificate has no Ed25519 key".into()))?;
        if self.pins.allows(&key) {
            Ok(())
        } else {
            Err(Error::General(
                "peer key is not a node of this block".into(),
            ))
        }
    }
}

impl PinnedVerifier {
    /// A peer this node dialed at `name` must show the key of the node at that address.
    fn check_at(
        &self,
        end_entity: &CertificateDer<'_>,
        name: &ServerName<'_>,
    ) -> Result<(), Error> {
        let key = ed25519_pubkey_of(end_entity)
            .ok_or(Error::General("peer certificate has no Ed25519 key".into()))?;
        let host = dialed_host(name).ok_or(Error::General("no peer address".into()))?;
        if self.pins.allows_at(&host, &key) {
            Ok(())
        } else {
            Err(Error::General(
                "peer key is not the node at this address".into(),
            ))
        }
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check_at(end_entity, server_name)
            .map(|_| ServerCertVerified::assertion())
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

impl ClientCertVerifier for PinnedVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(end_entity)
            .map(|_| ClientCertVerified::assertion())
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

/// What the cluster port lets in: its TLS ([`server_config`]), which checks a key against the pins in the
/// handshake, and the same pins, against which every request on the open connection is checked again.
#[derive(Clone)]
pub struct Door {
    /// Made with `pins`.
    pub tls: Arc<rustls::ServerConfig>,
    /// The nodes of the block now.
    pub pins: Arc<Pins>,
}

/// The cluster listener's TLS: a client certificate is required and checked against `pins`. No
/// connection goes on from an earlier one (rustls does that by itself, with a certificate it
/// remembers): the certificate would not be asked for, and a node that was taken out would come in
/// with it again and again.
pub fn server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    pins: Arc<Pins>,
) -> Result<Arc<rustls::ServerConfig>, String> {
    let verifier: Arc<dyn ClientCertVerifier> = PinnedVerifier::new(pins);
    let mut cfg = rustls::ServerConfig::builder_with_provider(Arc::new(hybrid_provider()))
        .with_protocol_versions(ONLY_TLS13)
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    cfg.send_tls13_tickets = 0;
    Ok(Arc::new(cfg))
}

/// The cluster client's TLS. `dangerous()` only means the chain check is replaced: the peer's key
/// is checked against `pins` instead, on every connection ([`server_config`] says why none goes on
/// from an earlier one).
pub fn client_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    pins: Arc<Pins>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    let verifier: Arc<dyn ServerCertVerifier> = PinnedVerifier::new(pins);
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(hybrid_provider()))
        .with_protocol_versions(ONLY_TLS13)
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    cfg.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(cfg))
}

/// Who may open a TLS connection to the admin port (ENTERPRISE27 B01, OD6). Today anyone who
/// reaches it through the firewall's `admin_from`: the bearer token decides. Per-operator mutual
/// TLS is the next step: a variant with the operators' keys (signed rows, as the cluster port's
/// peers are), checked by a [`ClientCertVerifier`] in [`admin_server_config`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminClients {
    /// No client certificate asked for.
    Anyone,
}

/// The admin port's TLS: the node's own certificate (its Ed25519 identity, as on the cluster
/// port), which azctl pins to the key of the node's signed `nodes` row ([`admin_client_config`]).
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
        let pins = Arc::new(Pins::default());
        let v = PinnedVerifier::new(pins.clone());
        assert!(v.check(&cert).is_err());
        pins.set(vec![(1, id.verifying_key().to_bytes())]);
        assert!(v.check(&cert).is_ok());
    }

    #[test]
    fn a_peer_dialed_at_its_address_must_show_its_own_key_not_another_node_s() {
        let (a, b) = (Seed::generate().identity(), Seed::generate().identity());
        let (cert_a, _) = node_identity(&a, "n1").unwrap();
        let (cert_b, _) = node_identity(&b, "n2").unwrap();
        let (key_a, key_b) = (a.verifying_key().to_bytes(), b.verifying_key().to_bytes());
        let pins = Arc::new(Pins::default());
        let v = PinnedVerifier::new(pins.clone());
        pins.set_nodes(vec![
            (1, "10.0.0.1:7000".into(), key_a),
            (2, "10.0.0.2:7000".into(), key_b),
        ]);
        let at = |ip: [u8; 4]| ServerName::from(std::net::IpAddr::from(ip));
        assert!(v.check_at(&cert_a, &at([10, 0, 0, 1])).is_ok());
        let swapped = v.check_at(&cert_b, &at([10, 0, 0, 1]));
        assert!(swapped.is_err(), "n2's key at n1's address");
        assert!(v.check(&cert_b).is_ok(), "inbound: any node of the block");
        let elsewhere = ServerName::try_from("n1.example").unwrap();
        assert!(v.check_at(&cert_a, &elsewhere).is_err(), "no node there");
        pins.set_nodes(vec![(1, "[fd00::1]:7000".into(), key_a)]);
        let v6 = ServerName::from("fd00:0::1".parse::<std::net::IpAddr>().unwrap());
        let same = v.check_at(&cert_a, &v6);
        assert!(same.is_ok(), "the same IPv6 address, written otherwise");
        let named = "N1.Internal:7000";
        pins.set_nodes(vec![(1, named.into(), key_a)]);
        let dns = ServerName::try_from("n1.internal").unwrap();
        assert!(v.check_at(&cert_a, &dns).is_ok(), "a host name, any case");
    }

    #[test]
    fn the_pins_name_the_node_a_key_belongs_to_and_no_node_for_a_key_two_rows_share() {
        let key = || Seed::generate().identity().verifying_key().to_bytes();
        let (a, b, stranger) = (key(), key(), key());
        let pins = Pins::default();
        pins.set_nodes(vec![
            (1, "10.0.0.1:7000".into(), a),
            (1, "10.42.0.1:7000".into(), a),
            (2, "10.0.0.2:7000".into(), b),
            (3, "10.0.0.3:7000".into(), b),
        ]);
        assert_eq!(pins.node_of(&a), Some(1), "one node at two addresses");
        let shared = pins.node_of(&b);
        assert_eq!(shared, None, "two rows with one key: which of them calls?");
        assert_eq!(pins.node_of(&stranger), None);
        pins.set(vec![(4, stranger)]);
        assert_eq!(pins.node_of(&stranger), Some(4));
        assert_eq!(pins.node_of(&a), None, "the pins follow the latest poll");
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

    /// Node to node and azctl to a node: the key exchange is a hybrid one. A peer that offers only
    /// classical exchanges, or only TLS 1.2, is refused by both ports, however right its key is,
    /// and our own client takes no server that knows only those.
    #[test]
    fn a_peer_that_knows_only_classical_key_exchanges_gets_no_connection() {
        use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
        let id = Seed::generate().identity();
        let key = id.verifying_key().to_bytes();
        let block = Arc::new(Pins::default());
        block.set_nodes(vec![(1, "10.0.0.1:7000".into(), key)]);
        let at = || ServerName::from(std::net::IpAddr::from([10, 0, 0, 1]));
        let identity = || node_identity(&id, "n1").unwrap();
        let classical = || rustls::crypto::CryptoProvider {
            kx_groups: vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1],
            ..default_provider()
        };
        let (c, k) = identity();
        let node = server_config(c, k, block.clone()).unwrap();
        let (c, k) = identity();
        let admin = admin_server_config(c, k, AdminClients::Anyone).unwrap();
        // ours to ours: a hybrid exchange on both ports
        let (c, k) = identity();
        let ours = client_config(c, k, block.clone()).unwrap();
        for (cfg, server) in [
            (ours, &node),
            (Arc::new(admin_client_config(key).unwrap()), &admin),
        ] {
            let mut client = rustls::ClientConnection::new(cfg, at()).unwrap();
            let mut server = rustls::ServerConnection::new(server.clone()).unwrap();
            handshake(&mut client, &mut server).unwrap();
            assert_eq!(
                client.negotiated_key_exchange_group().unwrap().name(),
                rustls::NamedGroup::X25519MLKEM768
            );
        }
        // a client with the right key and only classical exchanges, in TLS 1.3 and in TLS 1.2
        let versions: [&[&rustls::SupportedProtocolVersion]; 2] =
            [&[&rustls::version::TLS13], &[&rustls::version::TLS12]];
        for v in versions {
            for server in [&node, &admin] {
                let verifier: Arc<dyn ServerCertVerifier> = PinnedVerifier::new(block.clone());
                let (c, k) = identity();
                let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(classical()))
                    .with_protocol_versions(v)
                    .unwrap()
                    .dangerous()
                    .with_custom_certificate_verifier(verifier)
                    .with_client_auth_cert(vec![c], k)
                    .unwrap();
                let mut client = rustls::ClientConnection::new(Arc::new(cfg), at()).unwrap();
                let mut server = rustls::ServerConnection::new(server.clone()).unwrap();
                assert!(handshake(&mut client, &mut server).is_err());
            }
        }
        // a server with the right key that knows only classical exchanges
        let (c, k) = identity();
        let old = rustls::ServerConfig::builder_with_provider(Arc::new(classical()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![c], k)
            .unwrap();
        let cfg = Arc::new(admin_client_config(key).unwrap());
        let mut client = rustls::ClientConnection::new(cfg, at()).unwrap();
        let mut server = rustls::ServerConnection::new(Arc::new(old)).unwrap();
        assert!(handshake(&mut client, &mut server).is_err());
    }

    /// A node of the release before this one (its TLS preferred the classical exchange and knew
    /// the hybrid one) still speaks with a node of this release, in both directions: an update of
    /// a block node by node never splits it.
    #[test]
    fn a_node_of_the_release_before_still_gets_a_hybrid_connection() {
        use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
        let id = Seed::generate().identity();
        let block = Arc::new(Pins::default());
        block.set_nodes(vec![(
            1,
            "10.0.0.1:7000".into(),
            id.verifying_key().to_bytes(),
        )]);
        let at = || ServerName::from(std::net::IpAddr::from([10, 0, 0, 1]));
        let identity = || node_identity(&id, "n1").unwrap();
        let before = || {
            Arc::new(rustls::crypto::CryptoProvider {
                kx_groups: vec![
                    kx_group::X25519,
                    kx_group::SECP256R1,
                    kx_group::SECP384R1,
                    kx_group::X25519MLKEM768,
                ],
                ..default_provider()
            })
        };
        let (c, k) = identity();
        let verifier: Arc<dyn ServerCertVerifier> = PinnedVerifier::new(block.clone());
        let old_client = rustls::ClientConfig::builder_with_provider(before())
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_client_auth_cert(vec![c], k)
            .unwrap();
        let (c, k) = identity();
        let verifier: Arc<dyn ClientCertVerifier> = PinnedVerifier::new(block.clone());
        let old_server = rustls::ServerConfig::builder_with_provider(before())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![c], k)
            .unwrap();
        let (c, k) = identity();
        let new_client = client_config(c, k, block.clone()).unwrap();
        let (c, k) = identity();
        let new_server = server_config(c, k, block).unwrap();
        for (client, server) in [
            (Arc::new(old_client), new_server),
            (new_client, Arc::new(old_server)),
        ] {
            let mut client = rustls::ClientConnection::new(client, at()).unwrap();
            let mut server = rustls::ServerConnection::new(server).unwrap();
            handshake(&mut client, &mut server).unwrap();
            assert_eq!(
                server.negotiated_key_exchange_group().unwrap().name(),
                rustls::NamedGroup::X25519MLKEM768
            );
        }
    }

    /// The pin check holds for inbound connections too, not only for the peers this node dials.
    /// With no firewall in front of the cluster port (a 10G-uplink server without the optional
    /// node firewall), mutual TLS is the only wall: the server takes a client only with the key
    /// of a node of the block, proven in the handshake; a stranger's key or no certificate at all
    /// ends the handshake.
    #[test]
    fn an_inbound_peer_needs_the_key_of_a_node_of_the_block_and_a_stranger_or_no_certificate_is_refused(
    ) {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (server_id, member, stranger) = (
            Seed::generate().identity(),
            Seed::generate().identity(),
            Seed::generate().identity(),
        );
        let (server_cert, server_key) = node_identity(&server_id, "n1").unwrap();
        let block = Arc::new(Pins::default());
        block.set_nodes(vec![
            (
                1,
                "10.0.0.1:7000".into(),
                server_id.verifying_key().to_bytes(),
            ),
            (2, "10.0.0.2:7000".into(), member.verifying_key().to_bytes()),
        ]);
        let server_cfg = server_config(server_cert, server_key, block.clone()).unwrap();
        let dial = |who: &ed25519_dalek::SigningKey, name: &str| {
            let (cert, key) = node_identity(who, name).unwrap();
            let cfg = client_config(cert, key, block.clone()).unwrap();
            let to = ServerName::from(std::net::IpAddr::from([10, 0, 0, 1]));
            let mut client = rustls::ClientConnection::new(cfg, to).unwrap();
            let mut server = rustls::ServerConnection::new(server_cfg.clone()).unwrap();
            handshake(&mut client, &mut server)
        };
        assert!(dial(&member, "n2").is_ok(), "a node of the block gets in");
        let e = dial(&stranger, "n9").unwrap_err();
        assert!(e.to_string().contains("not a node of this block"), "{e}");
        // a client without any certificate: client authentication is mandatory
        let verifier: Arc<dyn ServerCertVerifier> = PinnedVerifier::new(block.clone());
        let bare = rustls::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        let to = ServerName::from(std::net::IpAddr::from([10, 0, 0, 1]));
        let mut client = rustls::ClientConnection::new(Arc::new(bare), to).unwrap();
        let mut server = rustls::ServerConnection::new(server_cfg.clone()).unwrap();
        assert!(
            handshake(&mut client, &mut server).is_err(),
            "no certificate, no connection"
        );
        // the node's own key from another address is still a node of the block inbound (the
        // server learns the key, not the address): what dials it is a block member either way
        assert!(PinnedVerifier::new(block).client_auth_mandatory());
    }
}
