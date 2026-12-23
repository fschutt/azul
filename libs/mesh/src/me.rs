//! This server, ready to make links: its keys, its TLS, and whom it lets in. What the two ends say to prove themselves is decided here once, for threads
//! ([`crate::link`]) and for tokio (`crate::open`).

use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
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
    ClientConfig, DigitallySignedStruct, ServerConfig, SignatureScheme,
};

use crate::{
    proof::{self, Claim, Part, EXPORTER_BYTES},
    record::{bad, denied, Kind},
    Id, SUITE,
};

/// The name of the protocol in TLS: a listener that serves other things too knows a link by it.
pub static PROTOCOL: &[u8] = b"azlin-mesh/1";
/// How long a link takes questions.
pub const LIFE: Duration = Duration::from_secs(3600);
/// The key exchanges that a computer of the future does not open: P-256 and X25519 with ML-KEM-768, P-384 with ML-KEM-1024.
static HYBRID: [u16; 3] = [0x11EB, 0x11EC, 0x11ED];
/// What stands before the 32 bytes of an Ed25519 key in its private (PKCS 8) form.
static PRIVATE: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];

/// Whether a network, by its name, has the server with this id as a member now. It is asked for every link and for every record on it, so it looks at the list that
/// holds at that moment ([`crate::kept::Kept::held`]) and at no copy.
pub type Members = Arc<dyn Fn(&str, &Id) -> bool + Send + Sync>;

/// Takes every key of TLS that signed its handshake: who the server is says the proof that follows, not this key.
#[derive(Debug)]
pub(crate) struct AnyKey(pub(crate) Arc<CryptoProvider>);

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
    members: Members,
    pub(crate) calls: Arc<ClientConfig>,
    pub(crate) answers: Arc<ServerConfig>,
}

impl std::fmt::Debug for Me {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Me").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Me {
    /// `keys` are the signing keys of this server, whose id the list names; `provider` does the TLS (`azlin_tls::strict_provider`); `members` says who is in.
    ///
    /// # Errors
    ///
    /// Keys of another suite, a provider with a key exchange that is not hybrid (it is refused, not left out: the program would believe that it is used), or
    /// one that knows no Ed25519.
    pub fn new(keys: SigningKeys, provider: Arc<CryptoProvider>, members: Members) -> Result<Me, String> {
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
        // Each link has a key exchange and proofs of its own, and nothing comes on a link that nobody asked for ([`crate::link::Link::is_stale`]).
        calls.resumption = Resumption::disabled();
        let mut answers = ServerConfig::builder_with_provider(provider).with_protocol_versions(only).map_err(text)?.with_no_client_auth().with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(key))));
        answers.alpn_protocols = vec![PROTOCOL.to_vec()];
        answers.send_tls13_tickets = 0;
        answers.session_storage = Arc::new(NoServerSessionStorage {});
        let id = Id::of(&keys.verify_keys());
        Ok(Me { keys, id, members, calls: Arc::new(calls), answers: Arc::new(answers) })
    }

    #[must_use]
    pub const fn id(&self) -> &Id {
        &self.id
    }
    /// Whether the network has this server as a member now, for a program that speaks something of its own on a link that is open (HTTP): it asks for every request.
    #[must_use]
    pub fn is_member(&self, network: &str, id: &Id) -> bool {
        *id != self.id && (self.members)(network, id)
    }

    /// The proof of this server to the server `other`.
    pub(crate) fn prove(&self, part: Part, network: &str, other: &Id, exporter: &[u8; EXPORTER_BYTES]) -> io::Result<Vec<u8>> {
        proof::make(&self.keys, part, network, other, exporter, &mut OsRng).map_err(bad)
    }

    /// The caller's proof to the server `wanted`.
    pub(crate) fn call(&self, network: &str, wanted: &Id, exporter: &[u8; EXPORTER_BYTES]) -> io::Result<Vec<u8>> {
        self.prove(Part::Caller, network, wanted, exporter)
    }

    /// Whether a link to the server `wanted` may be begun.
    pub(crate) fn may_call(&self, network: &str, wanted: &Id) -> io::Result<()> {
        if !self.is_member(network, wanted) {
            return Err(denied("this is no other server of the network"));
        }
        Ok(())
    }

    /// Judges the proof with which the server `wanted` answered.
    pub(crate) fn meet(&self, proof: &[u8], network: &str, wanted: &Id, exporter: &[u8; EXPORTER_BYTES]) -> io::Result<Proven> {
        let claim = Claim::read(proof).map_err(bad)?;
        if claim.id != *wanted || claim.network != network {
            return Err(denied("another server is at this address than the list names"));
        }
        claim.check(Part::Answerer, &self.id, exporter).map_err(|why| denied(&why.to_string()))?;
        Ok(self.proven(claim))
    }

    /// Judges the proof of a caller, and makes the one that answers it. Whether it is a member is asked before its signature is checked.
    pub(crate) fn admit(&self, proof: &[u8], exporter: &[u8; EXPORTER_BYTES]) -> io::Result<(Proven, Vec<u8>)> {
        let claim = Claim::read(proof).map_err(bad)?;
        self.may_call(&claim.network, &claim.id)?;
        claim.check(Part::Caller, &self.id, exporter).map_err(|why| denied(&why.to_string()))?;
        let proof = self.prove(Part::Answerer, &claim.network, &claim.id, exporter)?;
        Ok((self.proven(claim), proof))
    }

    fn proven(&self, claim: Claim) -> Proven {
        Proven { members: Arc::clone(&self.members), network: claim.network, peer: claim.id, since: Instant::now(), is_broken: false }
    }
}

/// Who is on the other side of a link, and what may still be said on it.
#[derive(Clone)]
pub(crate) struct Proven {
    members: Members,
    pub(crate) network: String,
    pub(crate) peer: Id,
    pub(crate) since: Instant,
    /// Something went wrong on it: what comes next could belong to an earlier question.
    pub(crate) is_broken: bool,
}

impl Proven {
    /// Whether a record of this kind may go to the other side, or come from it. A server that was taken out gets and says nothing from that moment on, in the
    /// middle of an answer too; a link past its [`LIFE`] ends the question that runs and takes no other.
    pub(crate) fn allows(&self, kind: Kind) -> io::Result<()> {
        if self.is_broken {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "the link broke before"));
        }
        if !(self.members)(&self.network, &self.peer) {
            return Err(denied("the other side is no server of this network any more"));
        }
        if kind == Kind::Ask && self.since.elapsed() >= LIFE {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the link is too old"));
        }
        Ok(())
    }

    /// Notes whether something went wrong.
    pub(crate) fn note<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        self.is_broken |= result.is_err();
        result
    }

    /// Whether it is time for a new link. The caller looks before each question, a minute before the link takes none any more.
    pub(crate) fn is_due(&self) -> bool {
        self.is_broken || self.since.elapsed() + Duration::from_secs(60) >= LIFE
    }
}
