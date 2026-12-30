//! This server, ready to make links: its keys, its TLS, and whom it lets in. What the two ends say to prove themselves is decided here once, for threads
//! ([`crate::link`]) and for tokio (`crate::open`).

use std::{
    fmt,
    sync::Arc,
    time::{Duration, Instant},
};

use azul_crypto::{
    rng::OsRng,
    sig::{SigningKeys, VerifyKeys},
    CryptoError, Rng,
};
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
    fault::Fault,
    proof::{self, Claim, Part, EXPORTER_BYTES},
    record::Kind,
    Id, NetworkKind, SUITE,
};

/// The name of the protocol in TLS: a listener that serves other things too knows a link by it.
pub static PROTOCOL: &[u8] = b"azlin-mesh/1";
/// How long a link takes questions.
pub const LIFE: Duration = Duration::from_secs(3600);
/// The key exchanges that a computer of the future does not open: P-256 and X25519 with ML-KEM-768, P-384 with ML-KEM-1024.
static HYBRID: [u16; 3] = [0x11EB, 0x11EC, 0x11ED];
/// What stands before the 32 bytes of an Ed25519 key in its private (PKCS 8) form.
static PRIVATE: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];

/// Whether a server is in a network now.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    Yes,
    No,
    /// The list cannot be read. Nobody gets in by that, and a person hears another reason than "no".
    NotKnown,
}

impl Member {
    pub(crate) const fn admit(self) -> Result<(), Fault> {
        match self {
            Member::Yes => Ok(()),
            Member::No => Err(Fault::NotMember),
            Member::NotKnown => Err(Fault::MemberNotKnown),
        }
    }
}

/// Whom this server lets in: whether a network, by its name, has the server with an id as a member now. All networks that it knows are of one kind.
#[derive(Clone)]
pub struct Members {
    kind: NetworkKind,
    ask: Arc<dyn Fn(&str, &Id) -> Member + Send + Sync>,
}

impl Members {
    /// `ask` is asked for every link and for every record on it, so it looks at the list that holds at that moment ([`crate::kept::Held::member`]) and at no copy.
    pub fn new(kind: NetworkKind, ask: impl Fn(&str, &Id) -> Member + Send + Sync + 'static) -> Members {
        Members { kind, ask: Arc::new(ask) }
    }

    #[must_use]
    pub const fn kind(&self) -> NetworkKind {
        self.kind
    }

    pub fn member(&self, network: &str, id: &Id) -> Member {
        (self.ask)(network, id)
    }
}

impl fmt::Debug for Members {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Members").field("kind", &self.kind).finish_non_exhaustive()
    }
}

/// Why this server cannot make links.
#[derive(Clone, Debug, PartialEq)]
pub enum NoMe {
    /// Its signing keys are of another suite.
    OtherSuite,
    /// The TLS provider has a key exchange that is not hybrid, or none. It is refused and not left out: the program would believe that it is used.
    NotHybrid,
    /// The system gave no randomness.
    NoRandomness,
    /// The provider does not give the public part of its key.
    NoKey,
    Tls(rustls::Error),
}

impl fmt::Display for NoMe {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoMe::OtherSuite => out.write_str("a server signs with keys of suite 3"),
            NoMe::NotHybrid => out.write_str("the TLS of a link takes hybrid key exchange only"),
            NoMe::NoRandomness => out.write_str("the system gave no randomness"),
            NoMe::NoKey => out.write_str("the TLS provider does not give the public part of its key"),
            NoMe::Tls(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for NoMe {}

impl From<rustls::Error> for NoMe {
    fn from(error: rustls::Error) -> NoMe {
        NoMe::Tls(error)
    }
}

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

/// What a proof is for. Whoever makes one gets these values and writes the signed text himself.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    pub part: Part,
    pub kind: NetworkKind,
    pub network: &'a str,
    /// The server that reads the proof.
    pub other: &'a Id,
    pub exporter: &'a [u8; EXPORTER_BYTES],
}

/// Why a server cannot say who it is.
#[derive(Clone, Debug)]
pub enum NotProved {
    /// The keys, or the randomness of the system.
    Crypto(CryptoError),
    /// The program that has the keys gave no proof, and why.
    NoAnswer(String),
}

impl fmt::Display for NotProved {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotProved::Crypto(error) => error.fmt(out),
            NotProved::NoAnswer(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for NotProved {}

/// Whoever has the signing keys of this server. That can be another program, which gives each proof and never the keys. An example: a storage server reads what
/// strangers send, and its keys lie in a program beside it that has no network.
pub trait Keys: Send + Sync {
    /// The public halves. The id of this server is made of them.
    fn public(&self) -> VerifyKeys;

    /// Makes one proof. It is called where the link is made, so it may take as long as a signature takes, and a program that does not answer has to end it itself.
    ///
    /// # Errors
    ///
    /// [`NotProved`].
    fn prove(&self, wanted: &Wanted<'_>) -> Result<Vec<u8>, NotProved>;
}

/// The keys in this program.
impl Keys for SigningKeys {
    fn public(&self) -> VerifyKeys {
        self.verify_keys()
    }

    fn prove(&self, wanted: &Wanted<'_>) -> Result<Vec<u8>, NotProved> {
        let Wanted { part, kind, network, other, exporter } = *wanted;
        proof::make(self, part, kind, network, other, exporter, &mut OsRng).map_err(NotProved::Crypto)
    }
}

impl<K: Keys + ?Sized> Keys for Arc<K> {
    fn public(&self) -> VerifyKeys {
        (**self).public()
    }

    fn prove(&self, wanted: &Wanted<'_>) -> Result<Vec<u8>, NotProved> {
        (**self).prove(wanted)
    }
}

/// This server, ready to make links. One for the program.
pub struct Me {
    keys: Box<dyn Keys>,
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
    /// `keys` has the signing keys of this server, whose id the list names; `provider` does the TLS (`azlin_tls::strict_provider`); `members` says who is in.
    ///
    /// # Errors
    ///
    /// [`NoMe`].
    pub fn new(keys: impl Keys + 'static, provider: Arc<CryptoProvider>, members: Members) -> Result<Me, NoMe> {
        let named = keys.public();
        if named.suite != SUITE {
            return Err(NoMe::OtherSuite);
        }
        if provider.kx_groups.is_empty() || provider.kx_groups.iter().any(|group| !HYBRID.contains(&u16::from(group.name()))) {
            return Err(NoMe::NotHybrid);
        }
        let mut private = PRIVATE.to_vec();
        let mut seed = [0u8; 32];
        OsRng.fill(&mut seed).map_err(|_| NoMe::NoRandomness)?;
        private.extend_from_slice(&seed);
        let key = provider.key_provider.load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(private)))?;
        let public = key.public_key().ok_or(NoMe::NoKey)?.as_ref().to_vec();
        let key = CertifiedKey::new(vec![CertificateDer::from(public)], key);

        let only = &[&rustls::version::TLS13];
        let mut calls = ClientConfig::builder_with_provider(Arc::clone(&provider)).with_protocol_versions(only)?.dangerous().with_custom_certificate_verifier(Arc::new(AnyKey(Arc::clone(&provider)))).with_no_client_auth();
        calls.alpn_protocols = vec![PROTOCOL.to_vec()];
        calls.enable_sni = false;
        // Each link has a key exchange and proofs of its own, and nothing comes on a link that nobody asked for ([`crate::link::Link::is_stale`]).
        calls.resumption = Resumption::disabled();
        let mut answers = ServerConfig::builder_with_provider(provider).with_protocol_versions(only)?.with_no_client_auth().with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(key))));
        answers.alpn_protocols = vec![PROTOCOL.to_vec()];
        answers.send_tls13_tickets = 0;
        answers.session_storage = Arc::new(NoServerSessionStorage {});
        let id = Id::of(&named);
        Ok(Me { keys: Box::new(keys), id, members, calls: Arc::new(calls), answers: Arc::new(answers) })
    }

    #[must_use]
    pub const fn id(&self) -> &Id {
        &self.id
    }
    /// Whether the network has this other server as a member now, for a program that speaks something of its own on a link that is open (HTTP): it asks for every
    /// request.
    pub fn member(&self, network: &str, id: &Id) -> Member {
        if *id == self.id { Member::No } else { self.members.member(network, id) }
    }

    /// The proof of this server to the server `other`.
    pub(crate) fn prove(&self, part: Part, network: &str, other: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<Vec<u8>, Fault> {
        self.keys.prove(&Wanted { part, kind: self.members.kind(), network, other, exporter }).map_err(Fault::Own)
    }

    /// The caller's proof to the server `wanted`.
    pub(crate) fn call(&self, network: &str, wanted: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<Vec<u8>, Fault> {
        self.prove(Part::Caller, network, wanted, exporter)
    }

    /// Whether a link to the server `wanted` may be begun.
    pub(crate) fn may_call(&self, network: &str, wanted: &Id) -> Result<(), Fault> {
        self.member(network, wanted).admit()
    }

    /// Judges the proof with which the server `wanted` answered.
    pub(crate) fn meet(&self, proof: &[u8], network: &str, wanted: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<Proven, Fault> {
        let claim = Claim::read(proof)?;
        if claim.id != *wanted || claim.network != network {
            return Err(Fault::OtherServer);
        }
        claim.check(Part::Answerer, self.members.kind(), &self.id, exporter)?;
        Ok(self.proven(claim))
    }

    /// Judges the proof of a caller, and makes the one that answers it. Whether it is a member is asked before its signature is checked.
    pub(crate) fn admit(&self, proof: &[u8], exporter: &[u8; EXPORTER_BYTES]) -> Result<(Proven, Vec<u8>), Fault> {
        let claim = Claim::read(proof)?;
        self.may_call(&claim.network, &claim.id)?;
        claim.check(Part::Caller, self.members.kind(), &self.id, exporter)?;
        let proof = self.prove(Part::Answerer, &claim.network, &claim.id, exporter)?;
        Ok((self.proven(claim), proof))
    }

    fn proven(&self, claim: Claim) -> Proven {
        Proven { members: self.members.clone(), network: claim.network, peer: claim.id, since: Instant::now(), is_broken: false }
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
    pub(crate) fn allows(&self, kind: Kind) -> Result<(), Fault> {
        if self.is_broken {
            return Err(Fault::Broken);
        }
        self.members.member(&self.network, &self.peer).admit()?;
        if kind == Kind::Ask && self.since.elapsed() >= LIFE {
            return Err(Fault::TooOld);
        }
        Ok(())
    }

    /// Notes whether something went wrong.
    pub(crate) fn note<T>(&mut self, result: Result<T, Fault>) -> Result<T, Fault> {
        self.is_broken |= result.is_err();
        result
    }

    /// Whether it is time for a new link. The caller looks before each question, a minute before the link takes none any more.
    pub(crate) fn is_due(&self) -> bool {
        self.is_broken || self.since.elapsed() + Duration::from_secs(60) >= LIFE
    }
}

#[cfg(test)]
#[path = "me_test.rs"]
mod tests;
