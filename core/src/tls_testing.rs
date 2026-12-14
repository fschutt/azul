//! Ephemeral Ed25519 certificate authorities and loopback TLS test servers (for tests only).
//!
//! [`TestCa`] issues runtime certificates for `127.0.0.1`; [`serve_tls`] and
//! [`serve_tls_with`] accept loopback connections (including IMAP/SMTP preambles) and
//! return each connection's handshake error or first post-handshake line.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Arc},
};

use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::SigningKey;
use rustls::SignatureScheme;

/// One DER element: `tag`, its length, `body`.
fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = body.len();
    match u8::try_from(len) {
        // the short form: the length itself, below 128
        Ok(short) if short < 0x80 => out.push(short),
        _ => {
            let bytes = len.to_be_bytes();
            let first = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len() - 1);
            // 0x80 and how many length bytes follow
            let count = u8::try_from(bytes.len() - first).expect("a usize has at most 8 bytes");
            out.push(0x80 | count);
            out.extend_from_slice(&bytes[first..]);
        }
    }
    out.extend_from_slice(body);
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

/// The `AlgorithmIdentifier` of Ed25519 (1.3.101.112, no parameters).
fn ed25519_algorithm() -> Vec<u8> {
    seq(&[tlv(0x06, &[0x2b, 0x65, 0x70])])
}

/// `CN=<name>`.
fn name(common_name: &str) -> Vec<u8> {
    let attribute = seq(&[tlv(0x06, &[0x55, 0x04, 0x03]), tlv(0x0c, common_name.as_bytes())]);
    seq(&[tlv(0x31, &attribute)])
}

/// One extension: its OID (the body of the OID element), whether it is critical, its value.
fn extension(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut parts = vec![tlv(0x06, oid)];
    if critical {
        parts.push(tlv(0x01, &[0xff]));
    }
    parts.push(tlv(0x04, value));
    seq(&parts)
}

/// 32 bytes no other run of the tests shares (no crate of randomness needed for a test key).
fn fresh_bytes() -> [u8; 32] {
    use std::hash::{BuildHasher, Hasher};
    let mut out = [0u8; 32];
    for chunk in out.chunks_mut(8) {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    out
}

/// A throwaway Ed25519 key: the PKCS#8 a server loads, and the signing key the provider made of it.
///
/// The provider (rustls with the pure-Rust crypto of azul's HTTP client) signs and reports the
/// public key, so this file needs no crate of signatures of its own.
struct TestKey {
    pkcs8: Vec<u8>,
    signing: Arc<dyn SigningKey>,
}

impl std::fmt::Debug for TestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestKey").finish_non_exhaustive()
    }
}

impl TestKey {
    /// A new key from a fresh seed.
    fn new() -> Self {
        // PKCS#8 v1 of an Ed25519 key (RFC 8410): the fixed prefix, then the 32-byte seed.
        let mut pkcs8 = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        pkcs8.extend_from_slice(&fresh_bytes());
        let signing = rustls_rustcrypto::provider()
            .key_provider
            .load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.clone())))
            .expect("an Ed25519 seed makes a key");
        Self { pkcs8, signing }
    }

    /// The public key as a `SubjectPublicKeyInfo`, DER.
    fn spki(&self) -> Vec<u8> {
        self.signing
            .public_key()
            .expect("an Ed25519 key reports its public key")
            .as_ref()
            .to_vec()
    }

    /// The Ed25519 signature of `message`.
    fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.signing
            .choose_scheme(&[SignatureScheme::ED25519])
            .expect("the key signs with Ed25519")
            .sign(message)
            .expect("an Ed25519 signature")
    }
}

/// A certificate signed with `issuer_key`: `subject` named, `key` its public key, `extensions`.
fn certificate(
    issuer: &str,
    issuer_key: &TestKey,
    subject: &str,
    key: &TestKey,
    extensions: &[Vec<u8>],
) -> Vec<u8> {
    let mut serial = fresh_bytes()[..8].to_vec();
    serial[0] &= 0x7f;
    serial[0] |= 0x01;
    let validity = seq(&[
        tlv(0x17, b"200101000000Z"),
        tlv(0x17, b"491231235959Z"),
    ]);
    let spki = key.spki();
    let tbs = seq(&[
        tlv(0xa0, &tlv(0x02, &[0x02])),
        tlv(0x02, &serial),
        ed25519_algorithm(),
        name(issuer),
        validity,
        name(subject),
        spki,
        tlv(0xa3, &seq(extensions)),
    ]);
    let signature = issuer_key.sign(&tbs);
    let mut bits = vec![0u8];
    bits.extend_from_slice(&signature);
    seq(&[tbs, ed25519_algorithm(), tlv(0x03, &bits)])
}

/// A throwaway root certificate authority.
#[derive(Debug)]
pub struct TestCa {
    name: String,
    key: TestKey,
    /// The root certificate, DER.
    pub cert_der: Vec<u8>,
    /// The root certificate, PEM: what an app pins.
    pub cert_pem: String,
}

/// The roots of `cas`, one PEM entry each: what a test pins or distrusts.
#[must_use]
pub fn pems(cas: &[&TestCa]) -> azul_css::StringVec {
    azul_css::StringVec::from_vec(
        cas.iter()
            .map(|ca| azul_css::AzString::from(ca.cert_pem.clone()))
            .collect(),
    )
}

/// A server's certificate chain and its private key (PKCS#8, DER).
#[derive(Debug)]
pub struct ServerCert {
    pub chain: Vec<Vec<u8>>,
    pub key_pkcs8: Vec<u8>,
}

impl TestCa {
    /// A new root named `name` (`CN=<name>`), with a key made now.
    #[must_use]
    pub fn new(name: &str) -> Self {
        let key = TestKey::new();
        let basic_constraints = extension(&[0x55, 0x1d, 0x13], true, &seq(&[tlv(0x01, &[0xff])]));
        let key_usage = extension(&[0x55, 0x1d, 0x0f], true, &tlv(0x03, &[0x01, 0x06]));
        let cert_der = certificate(name, &key, name, &key, &[basic_constraints, key_usage]);
        Self {
            name: name.to_string(),
            cert_pem: crate::tls::pem_certificate(&cert_der),
            cert_der,
            key,
        }
    }

    /// A certificate for the loopback address 127.0.0.1 and the name `localhost` under this
    /// root.
    #[must_use]
    pub fn server_for_loopback(&self) -> ServerCert {
        let key = TestKey::new();
        let names = seq(&[tlv(0x87, &[127, 0, 0, 1]), tlv(0x82, b"localhost")]);
        let san = extension(&[0x55, 0x1d, 0x11], false, &names);
        let server_auth = [0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
        let eku = extension(&[0x55, 0x1d, 0x25], false, &seq(&[tlv(0x06, &server_auth)]));
        let leaf = certificate(&self.name, &self.key, "127.0.0.1", &key, &[san, eku]);
        ServerCert {
            chain: vec![leaf, self.cert_der.clone()],
            key_pkcs8: key.pkcs8,
        }
    }
}

/// What a connection to [`serve_tls`] did: the request line read after the handshake, or why
/// the handshake failed.
pub type Seen = Result<String, String>;

/// What a server of [`serve_tls_with`] says around its handshake.
#[derive(Debug, Clone, Copy)]
pub enum Protocol {
    /// HTTP: the request line is read and answered `200 ok` (what [`serve_tls`] does).
    Http,
    /// Protocol where the server sends an initial greeting after TLS handshake (e.g. IMAP
    /// `* OK` or implicit-TLS SMTP `220`), returning `Ok("handshake")`.
    Greeting(&'static str),
    /// SMTP STARTTLS upgrade: sends plaintext `220`/EHLO preamble, upgrades to TLS,
    /// answers post-upgrade EHLO, and returns `Ok("starttls")`.
    SmtpStartTls,
    /// HTTP: the request line is read and answered `302 Found` with this `Location` (a full
    /// URL, for a test of what a client does on a redirect to another host).
    Redirect(&'static str),
}

/// A TLS server on a loopback port with `cert`: every connection completes the handshake (or
/// not) and, when it did, its first line is read and answered `200 ok`.
///
/// It returns the port, and what each connection did. It knows the hybrid groups and the classical
/// ones, as a server of today that has been updated does: a client of the tree (hybrid groups
/// only) reaches it. For a server that has no hybrid group use [`serve_tls_classical_only`].
#[must_use]
pub fn serve_tls(cert: ServerCert) -> (u16, mpsc::Receiver<Seen>) {
    serve_tls_with(cert, Protocol::Http)
}

/// Variant of [`serve_tls`] that drives `protocol` around the TLS handshake.
///
/// # Panics
///
/// Panics if the test certificate fails to load or no loopback port can be bound.
#[must_use]
pub fn serve_tls_with(cert: ServerCert, protocol: Protocol) -> (u16, mpsc::Receiver<Seen>) {
    serve(cert, protocol, rustls_rustcrypto::provider_hybrid(), Reports::default())
}

/// A server like [`serve_tls`] that knows classical key exchange groups only (X25519, P-256,
/// P-384), as most servers of today do.
///
/// A client that offers the post-quantum hybrid groups only is refused by it with a handshake
/// failure.
///
/// # Panics
///
/// As [`serve_tls_with`].
#[must_use]
pub fn serve_tls_classical_only(cert: ServerCert) -> (u16, mpsc::Receiver<Seen>) {
    serve_tls_classical_only_with(cert, Protocol::Http)
}

/// [`serve_tls_classical_only`] for a server that drives `protocol` around the handshake.
///
/// # Panics
///
/// As [`serve_tls_with`].
#[must_use]
pub fn serve_tls_classical_only_with(cert: ServerCert, protocol: Protocol) -> (u16, mpsc::Receiver<Seen>) {
    serve(cert, protocol, rustls_rustcrypto::provider(), Reports::default())
}

/// A server like [`serve_tls`], on the provider with the hybrid groups first.
///
/// It returns the port, what each connection did, and for each connection the code point of the
/// key exchange group its handshake ended with (0x11ED is `SecP384r1MLKEM1024`, 0x11EC is
/// `X25519MLKEM768`, 0 if none was recorded).
///
/// # Panics
///
/// As [`serve_tls_with`].
#[must_use]
pub fn serve_tls_hybrid(
    cert: ServerCert,
) -> (u16, mpsc::Receiver<Seen>, mpsc::Receiver<u16>) {
    let (groups, negotiated) = mpsc::channel();
    let reports = Reports { groups: Some(groups), retries: None };
    let (port, saw) = serve(cert, Protocol::Http, rustls_rustcrypto::provider_hybrid(), reports);
    (port, saw, negotiated)
}

/// A server that knows one key exchange group only, `code` (a code point: 0x11EC
/// `X25519MLKEM768`, 0x11ED `SecP384r1MLKEM1024`, 0x001D `X25519`).
///
/// A client whose first key share is for another group is sent a `HelloRetryRequest`. The server
/// returns the port and what each connection did. It reports, for each connection, the code point
/// of the group it ended with and whether it needed a `HelloRetryRequest`.
///
/// # Panics
///
/// As [`serve_tls_with`], and if the provider has no group with this code point.
#[must_use]
pub fn serve_tls_group_only(
    cert: ServerCert,
    code: u16,
) -> (u16, mpsc::Receiver<Seen>, mpsc::Receiver<u16>, mpsc::Receiver<bool>) {
    serve_tls_group_only_with(cert, code, Protocol::Http)
}

/// [`serve_tls_group_only`] for a server that drives `protocol` around the handshake (an IMAP or
/// SMTP greeting, an SMTP STARTTLS upgrade).
///
/// # Panics
///
/// As [`serve_tls_group_only`].
#[must_use]
pub fn serve_tls_group_only_with(
    cert: ServerCert,
    code: u16,
    protocol: Protocol,
) -> (u16, mpsc::Receiver<Seen>, mpsc::Receiver<u16>, mpsc::Receiver<bool>) {
    let mut provider = rustls_rustcrypto::provider_hybrid();
    provider.kx_groups.retain(|group| u16::from(group.name()) == code);
    assert!(!provider.kx_groups.is_empty(), "the provider has no group {code:#06x}");
    let (code_sender, code_receiver) = mpsc::channel();
    let (flag_sender, flag_receiver) = mpsc::channel();
    let reports = Reports { groups: Some(code_sender), retries: Some(flag_sender) };
    let (port, saw) = serve(cert, protocol, provider, reports);
    (port, saw, code_receiver, flag_receiver)
}

/// What a server tells about the handshakes it completed.
#[derive(Clone, Default)]
struct Reports {
    /// The code point of the key exchange group each ended with.
    groups: Option<mpsc::Sender<u16>>,
    /// Whether each needed a `HelloRetryRequest`.
    retries: Option<mpsc::Sender<bool>>,
}

/// The server behind [`serve_tls_with`], [`serve_tls_hybrid`] and [`serve_tls_group_only`]:
/// `provider` for the handshake, and `reports` for what it tells.
fn serve(
    cert: ServerCert,
    protocol: Protocol,
    provider: rustls::crypto::CryptoProvider,
    reports: Reports,
) -> (u16, mpsc::Receiver<Seen>) {
    let provider = Arc::new(provider);
    let chain = cert
        .chain
        .into_iter()
        .map(rustls::pki_types::CertificateDer::from)
        .collect();
    let key = PrivateKeyDer::Pkcs8(cert.key_pkcs8.into());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the provider's protocol versions")
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .expect("the test certificate loads");
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (seen, saw) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let config = config.clone();
            let seen = seen.clone();
            let reports = reports.clone();
            std::thread::spawn(move || answer(stream, &config, protocol, &seen, &reports));
        }
    });
    (port, saw)
}

/// One connection of [`serve`].
fn answer(
    mut stream: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    protocol: Protocol,
    seen: &mpsc::Sender<Seen>,
    reports: &Reports,
) {
    if matches!(protocol, Protocol::SmtpStartTls) && smtp_until_starttls(&mut stream).is_none() {
        drop(seen.send(Err("the client never asked for STARTTLS".to_string())));
        return;
    }
    let Ok(conn) = rustls::ServerConnection::new(config.clone()) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(conn, stream);
    while tls.conn.is_handshaking() {
        if let Err(e) = tls.conn.complete_io(&mut tls.sock) {
            drop(seen.send(Err(e.to_string())));
            return;
        }
    }
    if let Some(groups) = &reports.groups {
        let code = tls
            .conn
            .negotiated_key_exchange_group()
            .map_or(0, |group| u16::from(group.name()));
        let _ = groups.send(code);
    }
    if let Some(retries) = &reports.retries {
        let retried = tls.conn.handshake_kind() == Some(rustls::HandshakeKind::FullWithHelloRetryRequest);
        let _ = retries.send(retried);
    }
    match protocol {
        Protocol::Http => answer_http(&mut tls, seen, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"),
        Protocol::Redirect(location) => answer_http(
            &mut tls,
            seen,
            &format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ),
        Protocol::Greeting(greeting) => {
            drop(seen.send(Ok("handshake".to_string())));
            drop(tls.write_all(greeting.as_bytes()));
        }
        Protocol::SmtpStartTls => {
            drop(seen.send(Ok("starttls".to_string())));
            let mut line = String::new();
            if BufReader::new(&mut tls).read_line(&mut line).unwrap_or(0) > 0 {
                drop(tls.write_all(b"250 test\r\n"));
            }
        }
    }
    drop(tls.flush());
    tls.conn.send_close_notify();
    drop(tls.conn.complete_io(&mut tls.sock));
}

/// Drives the plaintext SMTP greeting/EHLO preamble up to `STARTTLS` and replies `220`;
/// returns `None` if the client disconnects before requesting `STARTTLS`.
fn smtp_until_starttls(stream: &mut TcpStream) -> Option<()> {
    stream.write_all(b"220 test ESMTP\r\n").ok()?;
    // Drop the buffered reader before TLS handshake: the client sends no bytes after
    // STARTTLS until it reads 220, so no TLS data can be buffered.
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let command = line.trim_end().to_ascii_uppercase();
        if command.starts_with("EHLO") || command.starts_with("HELO") {
            stream.write_all(b"250-test\r\n250 STARTTLS\r\n").ok()?;
        } else if command == "STARTTLS" {
            stream.write_all(b"220 go ahead\r\n").ok()?;
            return Some(());
        } else {
            stream.write_all(b"502 not here\r\n").ok()?;
        }
    }
}

/// The request line of an HTTP request, reported, and `reply` for it.
fn answer_http(
    tls: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
    seen: &mpsc::Sender<Seen>,
    reply: &str,
) {
    let mut line = String::new();
    let mut reader = BufReader::new(&mut *tls);
    match reader.read_line(&mut line) {
        Ok(_) => {
            drop(seen.send(Ok(line.trim_end().to_string())));
        }
        Err(e) => {
            drop(seen.send(Err(e.to_string())));
            return;
        }
    }
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    drop(tls.write_all(reply.as_bytes()));
}
