//! A connection between two servers over TCP, for programs that work with threads.
//!
//! 1. TLS 1.3 with hybrid key exchange only. The key of this TLS is made anew at each start of the program and proves nothing; there is no certificate.
//! 2. The caller proves who it is ([`crate::proof`]). The answerer looks whether that is a member before it checks a signature, so a stranger costs a hash.
//! 3. The answerer proves who it is. The caller sends its first question only when this is the server that it wanted.
//!
//! After that both sides send records: one byte that says what it is, four bytes of length, and the bytes. One question runs on a link at a time.
//!
//! **A server that is taken out of the list** loses its open links too: [`Link::question`] gives no question to the program without asking whether its sender is a
//! member at that moment. And no link is older than [`LIFE`].

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azul_crypto::{rng::OsRng, sig::SigningKeys, Rng};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        Resumption,
    },
    crypto::{verify_tls13_signature_with_raw_key, CryptoProvider},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage},
    sign::CertifiedKey,
    ClientConfig, ClientConnection, Connection, DigitallySignedStruct, ServerConfig, ServerConnection, SignatureScheme,
};

use crate::{
    proof::{self, Claim, Part, EXPORTER, EXPORTER_BYTES},
    Id, SUITE,
};

/// The name of the protocol in TLS: a listener that serves other things too knows a link by it.
pub static PROTOCOL: &[u8] = b"azlin-mesh/1";
/// The most bytes of one record.
pub const MOST_RECORD: usize = 160 * 1024;
/// How long a link may be used.
pub const LIFE: Duration = Duration::from_secs(3600);
/// The key exchanges that a computer of the future does not open: P-256 and X25519 with ML-KEM-768, P-384 with ML-KEM-1024.
static HYBRID: [u16; 3] = [0x11EB, 0x11EC, 0x11ED];
/// What stands before the 32 bytes of an Ed25519 key in its private (PKCS 8) form.
static PRIVATE: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];

/// What a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The start of a question.
    Ask,
    /// The start of an answer.
    Reply,
    /// A piece of what belongs to it.
    Data,
    /// Its end.
    End,
}

/// The record of the two proofs. Nobody can send it once the link is there.
const PROOF: u8 = 0;

impl Kind {
    const fn byte(self) -> u8 {
        match self {
            Kind::Ask => 1,
            Kind::Reply => 2,
            Kind::Data => 3,
            Kind::End => 4,
        }
    }

    const fn of(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Ask),
            2 => Some(Kind::Reply),
            3 => Some(Kind::Data),
            4 => Some(Kind::End),
            _ => None,
        }
    }
}

fn bad(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

fn denied(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

fn late() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the other server did not answer in time")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Takes every key of TLS that signed its handshake: who the server is says the proof that follows, not this key.
#[derive(Debug)]
struct AnyKey(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyKey {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("a link is TLS 1.3".to_string()))
    }

    fn verify_tls13_signature(&self, message: &[u8], key: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature_with_raw_key(message, &SubjectPublicKeyInfoDer::from(key.as_ref()), signed, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// This server, ready to make links. One for the program.
pub struct Me {
    keys: SigningKeys,
    id: Id,
    calls: Arc<ClientConfig>,
    answers: Arc<ServerConfig>,
}

impl std::fmt::Debug for Me {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Me").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Me {
    /// `keys` are the signing keys of this server, whose id the list names; `provider` does the TLS.
    ///
    /// # Errors
    ///
    /// Keys of another suite, a provider with a key exchange that is not hybrid (it is refused, not left out: the program would believe that it is used), or
    /// one that knows no Ed25519.
    pub fn new(keys: SigningKeys, provider: Arc<CryptoProvider>) -> Result<Me, String> {
        if keys.suite() != SUITE {
            return Err("a server signs with keys of suite 3".to_string());
        }
        if provider.kx_groups.is_empty() || provider.kx_groups.iter().any(|group| !HYBRID.contains(&u16::from(group.name()))) {
            return Err("the TLS of a link takes hybrid key exchange only".to_string());
        }
        let text = |error: rustls::Error| error.to_string();
        let mut private = PRIVATE.to_vec();
        let mut seed = [0u8; 32];
        OsRng.fill(&mut seed).map_err(|_| "the system gave no randomness".to_string())?;
        private.extend_from_slice(&seed);
        let key = provider.key_provider.load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(private))).map_err(text)?;
        let public = key.public_key().ok_or("the TLS provider does not give the public part of its key")?.as_ref().to_vec();
        let key = CertifiedKey::new(vec![CertificateDer::from(public)], key);

        let only = &[&rustls::version::TLS13];
        let mut calls = ClientConfig::builder_with_provider(Arc::clone(&provider)).with_protocol_versions(only).map_err(text)?.dangerous().with_custom_certificate_verifier(Arc::new(AnyKey(Arc::clone(&provider)))).with_no_client_auth();
        calls.alpn_protocols = vec![PROTOCOL.to_vec()];
        calls.enable_sni = false;
        // Each link has a key exchange and proofs of its own, and nothing comes on a link that nobody asked for (`Link::is_stale`).
        calls.resumption = Resumption::disabled();
        let mut answers = ServerConfig::builder_with_provider(provider).with_protocol_versions(only).map_err(text)?.with_no_client_auth().with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(key))));
        answers.alpn_protocols = vec![PROTOCOL.to_vec()];
        answers.send_tls13_tickets = 0;
        answers.session_storage = Arc::new(NoServerSessionStorage {});
        let id = Id::of(&keys.verify_keys());
        Ok(Me { keys, id, calls: Arc::new(calls), answers: Arc::new(answers) })
    }

    #[must_use]
    pub const fn id(&self) -> &Id {
        &self.id
    }
}

/// The socket, with an end to its patience: each read and write gets what is left until `deadline`.
struct Wire {
    stream: TcpStream,
    /// What was read from the stream before the link began.
    held: Vec<u8>,
    deadline: Instant,
}

impl Wire {
    fn left(&self) -> io::Result<Option<Duration>> {
        self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).map(Some).ok_or_else(late)
    }
}

fn patience(error: io::Error) -> io::Error {
    if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) { late() } else { error }
}

impl Read for Wire {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if !self.held.is_empty() {
            let count = self.held.len().min(into.len());
            into[..count].copy_from_slice(&self.held[..count]);
            self.held.drain(..count);
            return Ok(count);
        }
        self.stream.set_read_timeout(self.left()?)?;
        self.stream.read(into).map_err(patience)
    }
}

impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(self.left()?)?;
        self.stream.write(bytes).map_err(patience)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// TLS over a socket, before anybody has said who he is.
struct Unproven {
    tls: Connection,
    wire: Wire,
}

impl Unproven {
    /// Does the handshake of TLS.
    fn open(tls: Connection, stream: TcpStream, held: Vec<u8>, deadline: Instant) -> io::Result<Unproven> {
        let mut open = Unproven { tls, wire: Wire { stream, held, deadline } };
        while open.tls.is_handshaking() {
            open.tls.complete_io(&mut open.wire)?;
        }
        if open.tls.alpn_protocol() != Some(PROTOCOL) {
            return Err(bad("the other side speaks another protocol"));
        }
        Ok(open)
    }

    fn exporter(&self) -> io::Result<[u8; EXPORTER_BYTES]> {
        self.tls.export_keying_material([0u8; EXPORTER_BYTES], EXPORTER, None).map_err(bad)
    }

    fn send(&mut self, kind: u8, bytes: &[u8]) -> io::Result<()> {
        let length = u32::try_from(bytes.len()).ok().filter(|_| bytes.len() <= MOST_RECORD).ok_or_else(|| bad("a record is too long"))?;
        let mut head = [kind, 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let mut tls = rustls::Stream::new(&mut self.tls, &mut self.wire);
        tls.write_all(&head)?;
        tls.write_all(bytes)?;
        tls.flush()
    }

    fn receive(&mut self, most: usize) -> io::Result<(u8, Vec<u8>)> {
        let mut tls = rustls::Stream::new(&mut self.tls, &mut self.wire);
        let mut head = [0u8; 5];
        tls.read_exact(&mut head)?;
        let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if length > most {
            return Err(bad("a record is too long"));
        }
        let mut bytes = vec![0u8; length];
        tls.read_exact(&mut bytes)?;
        Ok((head[0], bytes))
    }

    fn claim(&mut self) -> io::Result<Claim> {
        match self.receive(proof::most_bytes())? {
            (PROOF, bytes) => Claim::read(&bytes).map_err(bad),
            _ => Err(bad("the other side does not say who it is")),
        }
    }
}

/// A link that is open: both sides have proved who they are.
pub struct Link {
    open: Unproven,
    network: String,
    peer: Id,
    since: Instant,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Link").field("network", &self.network).field("peer", &self.peer).finish_non_exhaustive()
    }
}

/// Opens a link on `stream` to the server `wanted` of `network`.
///
/// # Errors
///
/// `PermissionDenied` when another server is there or its proof does not hold; else the error of the connection. A server that does not know this one closes
/// the connection without a word.
pub fn call(me: &Me, stream: TcpStream, network: &str, wanted: &Id, deadline: Instant) -> io::Result<Link> {
    if *wanted == me.id {
        return Err(denied("a server makes no link to itself"));
    }
    let name = ServerName::IpAddress(stream.peer_addr()?.ip().into());
    let tls = ClientConnection::new(Arc::clone(&me.calls), name).map_err(bad)?;
    let mut open = Unproven::open(tls.into(), stream, Vec::new(), deadline)?;
    let exporter = open.exporter()?;
    let proof = proof::make(&me.keys, Part::Caller, network, wanted, &exporter, now(), &mut OsRng).map_err(bad)?;
    open.send(PROOF, &proof)?;
    let claim = open.claim()?;
    if claim.id != *wanted || claim.network != network {
        return Err(denied("another server is at this address than the list names"));
    }
    claim.check(Part::Answerer, &me.id, &exporter, now()).map_err(|why| denied(&why.to_string()))?;
    Ok(Link { open, network: network.to_string(), peer: *wanted, since: Instant::now() })
}

/// Answers a call on `stream`; `held` is what was read from it already. `admits` says whether the network has this server as a member, and may refuse it when
/// too much is going on: it is asked once the caller has said who it is and before its signature is checked.
///
/// # Errors
///
/// `PermissionDenied` for a caller that is no member or does not prove it; else the error of the connection.
pub fn answer(me: &Me, stream: TcpStream, held: Vec<u8>, admits: &mut dyn FnMut(&str, &Id) -> bool, deadline: Instant) -> io::Result<Link> {
    let tls = ServerConnection::new(Arc::clone(&me.answers)).map_err(bad)?;
    let mut open = Unproven::open(tls.into(), stream, held, deadline)?;
    let claim = open.claim()?;
    if claim.id == me.id || !admits(&claim.network, &claim.id) {
        return Err(denied("the caller is no other server of this network"));
    }
    let exporter = open.exporter()?;
    claim.check(Part::Caller, &me.id, &exporter, now()).map_err(|why| denied(&why.to_string()))?;
    let proof = proof::make(&me.keys, Part::Answerer, &claim.network, &claim.id, &exporter, now(), &mut OsRng).map_err(bad)?;
    open.send(PROOF, &proof)?;
    Ok(Link { open, network: claim.network, peer: claim.id, since: Instant::now() })
}

impl Link {
    /// The server on the other side.
    #[must_use]
    pub const fn peer(&self) -> &Id {
        &self.peer
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.network
    }

    /// The socket, to end the link from another thread.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.open.wire.stream.try_clone()
    }

    /// Sends one record, until `deadline` at the latest. After an error the link is of no use.
    ///
    /// # Errors
    ///
    /// The error of the connection, or a record over [`MOST_RECORD`].
    pub fn send(&mut self, kind: Kind, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        self.open.wire.deadline = deadline;
        self.open.send(kind.byte(), bytes)
    }

    /// Reads one record, until `deadline` at the latest. After an error the link is of no use.
    ///
    /// # Errors
    ///
    /// The error of the connection, or a record that is none.
    pub fn receive(&mut self, deadline: Instant) -> io::Result<(Kind, Vec<u8>)> {
        self.open.wire.deadline = deadline;
        let (kind, bytes) = self.open.receive(MOST_RECORD)?;
        Ok((Kind::of(kind).ok_or_else(|| bad("a record is of no known kind"))?, bytes))
    }

    /// Waits for the next question. `is_member` is asked when it has come: a server that was taken out while it was connected gets no answer any more.
    ///
    /// # Errors
    ///
    /// `PermissionDenied` for a server that is no member now, `TimedOut` for a link that is older than [`LIFE`]; else as [`Link::receive`].
    pub fn question(&mut self, is_member: &dyn Fn(&str, &Id) -> bool, deadline: Instant) -> io::Result<Vec<u8>> {
        let (kind, question) = self.receive(deadline)?;
        if !is_member(&self.network, &self.peer) {
            return Err(denied("the caller is no server of this network any more"));
        }
        if self.is_old() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the link is too old"));
        }
        if kind == Kind::Ask { Ok(question) } else { Err(bad("a question does not start as one")) }
    }

    /// Whether it is time for a new link. The caller looks before each question, a minute earlier than the answerer, who refuses.
    #[must_use]
    pub fn is_due(&self) -> bool {
        self.since.elapsed() + Duration::from_secs(60) >= LIFE
    }

    fn is_old(&self) -> bool {
        self.since.elapsed() >= LIFE
    }

    /// Whether the other side has closed the link, or sent something that nobody asked for: a link that waited is looked at before it is used again.
    #[must_use]
    pub fn is_stale(&mut self) -> bool {
        let waits = self.open.tls.process_new_packets().map_or(true, |state| state.plaintext_bytes_to_read() > 0 || state.peer_has_closed());
        let stream = &self.open.wire.stream;
        if waits || stream.set_nonblocking(true).is_err() {
            return true;
        }
        let quiet = matches!(stream.peek(&mut [0u8; 1]), Err(ref error) if error.kind() == io::ErrorKind::WouldBlock);
        !quiet || stream.set_nonblocking(false).is_err()
    }

    /// Makes the link look `age` older.
    #[cfg(test)]
    fn grow_old(&mut self, age: Duration) {
        self.since = self.since.checked_sub(age).unwrap();
    }
}

#[cfg(test)]
#[path = "link_test.rs"]
mod tests;
