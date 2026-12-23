//! The HTTPS server of the Azlin and azul programs: azproxy and the web backend of azul (`AZ_BACKEND=web://`) both serve with it, and it is the
//! only server code that names `rustls` and the TLS provider (the srcgate row of the call sites is this file).
//!
//! What is here, from the bottom:
//!
//! * [`load`] reads a certificate chain and a private key from PEM text, within the caps of [`Caps`], and refuses
//!   what would not serve: a chain with no certificate or too many, a key of another kind than the provider
//!   holds, a key that is not the key of the certificate (proved by a signature, because the provider can only
//!   compare the keys of one kind), a certificate that has run out or is not valid yet, a certificate that names no
//!   host and no address.
//! * [`Certificates`] is the table of the certificates in use: one for each site, by the host of the site. The TLS layer
//!   asks it with the server name the client sent (SNI), and a name that is not in the table, or a certificate that does
//!   not name the host it was asked for, gets no certificate and no handshake. A server with one certificate for all it serves
//!   (the web backend) puts it in with [`Certificates::set_only`]: every client gets that one, and the client checks the name. [`Certificates::set`] replaces the
//!   certificate of one site; a connection that is open keeps the one it began with, the next handshake takes the new
//!   one, so a rotation drops nothing.
//! * [`server_config`] is a TLS 1.3 server over that slot. TLS 1.2 is not offered. The key exchange is the
//!   hybrid post-quantum groups (P-384 with ML-KEM-1024, then X25519 with ML-KEM-768) first, with the classical groups
//!   after them ([`Policy::Hybrid`]), or the hybrid groups alone ([`Policy::PostQuantumOnly`]), where a client that
//!   knows none of them gets no answer. The number of handshakes of each kind is counted (`azproxy status`
//!   shows it).
//! * [`TlsStream`] is one connection: the handshake and every read are bounded by a deadline that the caller gives,
//!   so a client that sends one byte at a time cannot hold a connection longer than the deadline. [`Wire`] is a connection that is
//!   plain or TLS, for a server that has both.
//!
//! The provider is `rustls-rustcrypto-azul`, the same one that `azdrive` and the mail core use. Its README says that
//! it is not audited and that its ML-KEM crate is not audited either. ring, the other provider of the tree, has
//! classical groups only, and is not part of this program. Whoever needs a promise that stronger than "not audited"
//! should put a TLS front of an audited provider in front and let the program listen on the loopback.
//!
//! What is not checked here: that the chain leads to a root that browsers trust. A chain from a CDN's origin
//! authority leads to a root that only that CDN knows, and a chain of a public authority is checked by the visitor.

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};

use azul_crypto::{compat::sha256, tls::is_post_quantum};
use rustls::{
    crypto::CryptoProvider,
    pki_types::{
        pem::{self, PemObject},
        CertificateDer, PrivateKeyDer,
    },
    server::{AcceptedAlert, Acceptor, ClientHello, NoServerSessionStorage, ProducesTickets, ResolvesServerCert},
    sign::CertifiedKey,
    ServerConfig, ServerConnection, SignatureScheme,
};

pub mod der;
#[cfg(any(test, feature = "testing"))]
pub mod pki;
mod now;
mod wire;

pub use now::{Came, Left, Shake, Step};
pub use wire::Wire;

use der::Facts;

/// The value of the `Strict-Transport-Security` header, in seconds: 180 days.
pub const HSTS_SECONDS: u64 = 15_552_000;

/// The caps of what [`load`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// The bytes of a certificate chain file (PEM text).
    pub chain_bytes: usize,
    /// The certificates of a chain.
    pub chain_certs: usize,
    /// The bytes of a private key file (PEM text).
    pub key_bytes: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps { chain_bytes: 64 * 1024, chain_certs: 8, key_bytes: 8 * 1024 }
    }
}

/// Why a certificate or a setup is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// A stable word: `certificate-bad`, `certificate-too-big`, `certificate-expired`, `certificate-key` or `tls-setup`.
    pub code: &'static str,
    /// A plain sentence.
    pub message: String,
    /// The cap that was in the way: the name of the field of [`Caps`], with `-` for `_`.
    pub cap: Option<&'static str>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refused {}

/// How far in the future the start of a certificate may be before it is refused: a clock that is a day wrong is
/// not a reason to refuse a certificate that was just issued.
pub const START_SLACK_SECONDS: u64 = 86_400;

/// The application protocol the server offers. Nothing else is spoken.
static ALPN: &[u8] = b"http/1.1";

/// What the key proves itself with: the signatures the certificate kinds of the provider make.
static SCHEMES: [SignatureScheme; 7] = [
    SignatureScheme::ED25519,
    SignatureScheme::ECDSA_NISTP256_SHA256,
    SignatureScheme::ECDSA_NISTP384_SHA384,
    SignatureScheme::ECDSA_NISTP521_SHA512,
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA512,
];

/// The text the key signs once, to prove that it is the key of the certificate.
static PROOF: &[u8] = b"azlin tls-server certificate key proof 1";

/// What the key exchange may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// A client that lists a hybrid group gets a hybrid group, whatever else it lists first. A client that lists none
    /// is served with a classical group.
    Hybrid,
    /// The hybrid groups only: a client that knows none of them is refused.
    PostQuantumOnly,
}

impl Policy {
    /// The word of the config file and of the status.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Policy::Hybrid => "hybrid",
            Policy::PostQuantumOnly => "post-quantum-only",
        }
    }

    /// The policy of a word.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Policy> {
        [Policy::Hybrid, Policy::PostQuantumOnly].into_iter().find(|policy| policy.word() == word)
    }

}

fn refused(code: &'static str, message: String) -> Refused {
    Refused { code, message, cap: None }
}

fn over(cap: &'static str, message: String) -> Refused {
    Refused { code: "certificate-too-big", message, cap: Some(cap) }
}

/// A certificate chain with its key, read and checked.
#[derive(Debug)]
pub struct Loaded {
    /// What the TLS layer serves.
    pub key: Arc<CertifiedKey>,
    /// What the leaf says about itself.
    pub facts: Facts,
    /// The certificates of the chain.
    pub chain: usize,
    /// The SHA-256 of the leaf certificate: what tells one certificate from another in a status line.
    pub leaf_sha256: [u8; 32],
}

impl Loaded {
    /// Whole days from `now` until the leaf runs out; 0 when it has.
    #[must_use]
    pub fn days_left(&self, now: u64) -> u64 {
        self.facts.not_after.saturating_sub(now) / 86_400
    }

    /// Whether a host name is one the certificate is for (an exact name, or `*.` and one label).
    #[must_use]
    pub fn names_host(&self, host: &str) -> bool {
        names_host(&self.facts.names, host)
    }
}

/// Whether `host` (lower case, without a port) is among `names`.
#[must_use]
pub fn names_host(names: &[String], host: &str) -> bool {
    names.iter().any(|name| match name.strip_prefix("*.") {
        Some(rest) => host.split_once('.').is_some_and(|(label, tail)| !label.is_empty() && tail == rest),
        None => name == host,
    })
}

/// What is wrong with a PEM file. The errors of the parser quote the line they stopped at, and in a file that lost its
/// line breaks that line is the whole private key: nothing of them is ever printed.
fn pem_fault(error: &pem::Error) -> &'static str {
    match error {
        pem::Error::MissingSectionEnd { .. } => "a block has no line that ends it (-----END ...-----); a file that lost its line breaks looks like this",
        pem::Error::IllegalSectionStart { .. } => "a line that begins a block (-----BEGIN ...-----) is not whole; a file that lost its line breaks looks like this",
        pem::Error::Base64Decode(_) => "a block holds something that is not base64",
        pem::Error::NoItemsFound => "there is no such block in it",
        _ => "it cannot be read",
    }
}

/// Reads and checks a chain and a key, at the time `now` (seconds since 1970).
///
/// # Errors
///
/// A sentence for each way the pair is not usable; its code is `certificate-bad`, `certificate-too-big`,
/// `certificate-expired` or `certificate-key`.
pub fn load(chain_pem: &[u8], key_pem: &[u8], caps: &Caps, now: u64) -> Result<Loaded, Refused> {
    if chain_pem.len() > caps.chain_bytes {
        return Err(over("chain-bytes", format!("the certificate chain is {} bytes; the most is {}", chain_pem.len(), caps.chain_bytes)));
    }
    if key_pem.len() > caps.key_bytes {
        return Err(over("key-bytes", format!("the private key file is {} bytes; the most is {}", key_pem.len(), caps.key_bytes)));
    }
    let mut chain: Vec<CertificateDer<'static>> = Vec::new();
    for item in CertificateDer::pem_slice_iter(chain_pem) {
        let der = item.map_err(|error| refused("certificate-bad", format!("the certificate file is not PEM text of certificates: {}", pem_fault(&error))))?;
        if chain.len() >= caps.chain_certs {
            return Err(over("chain-certs", format!("the chain has more than {} certificates", caps.chain_certs)));
        }
        chain.push(der);
    }
    let Some(leaf) = chain.first() else {
        return Err(refused("certificate-bad", "the certificate file holds no certificate (a block that begins with -----BEGIN CERTIFICATE-----)".to_string()));
    };
    let facts = der::facts(leaf).ok_or_else(|| refused("certificate-bad", "the first certificate of the file cannot be read: it is not an X.509 certificate this program understands".to_string()))?;
    if facts.not_after <= now {
        return Err(refused("certificate-expired", format!("the certificate ran out on {}", der::utc_text(facts.not_after))));
    }
    if facts.not_before > now.saturating_add(START_SLACK_SECONDS) {
        return Err(refused("certificate-expired", format!("the certificate is not valid before {}", der::utc_text(facts.not_before))));
    }
    if facts.names.is_empty() && facts.addresses.is_empty() {
        return Err(refused("certificate-bad", "the certificate names no host (it has no subjectAltName with DNS names or addresses)".to_string()));
    }
    let private = PrivateKeyDer::from_pem_slice(key_pem).map_err(|error| refused("certificate-bad", format!("the key file holds no private key (PEM text of a PKCS#8, PKCS#1 or SEC1 key): {}", pem_fault(&error))))?;
    let provider = rustls_rustcrypto::provider();
    let leaf_sha256 = sha256(leaf);
    let certified = CertifiedKey::from_der(chain.clone(), private, &provider).map_err(|error| match error {
        rustls::Error::InconsistentKeys(_) => refused("certificate-key", "the private key is not the key of the certificate".to_string()),
        other => refused("certificate-bad", format!("the private key or the certificate is not one this program can serve with: {other}")),
    })?;
    proves_key(&provider, &certified, &facts)?;
    Ok(Loaded { key: Arc::new(certified), facts, chain: chain.len(), leaf_sha256 })
}

/// The key signs a text and the public key of the certificate checks it. The provider compares the keys of Ed25519
/// only; this is the check for every kind.
fn proves_key(provider: &CryptoProvider, certified: &CertifiedKey, facts: &Facts) -> Result<(), Refused> {
    let wrong = || refused("certificate-key", "the private key is not the key of the certificate".to_string());
    let signer = certified.key.choose_scheme(&SCHEMES).ok_or_else(|| refused("certificate-bad", "the private key is of a kind this program does not sign with".to_string()))?;
    let signature = signer.sign(PROOF).map_err(|error| refused("certificate-bad", format!("the private key cannot sign: {error}")))?;
    let scheme = signer.scheme();
    let (_, algorithms) = provider.signature_verification_algorithms.mapping.iter().find(|(known, _)| *known == scheme).ok_or_else(wrong)?;
    if algorithms.iter().any(|algorithm| algorithm.verify_signature(&facts.public_key, PROOF, &signature).is_ok()) {
        Ok(())
    } else {
        Err(wrong())
    }
}

/// The certificates in use, one for each site by the host of the site, and the count of the handshakes by the kind
/// of their key exchange. It is shared by the listener (which reads it at each handshake) and by the thread that
/// renews the certificates (which sets them).
#[derive(Debug, Default)]
pub struct Certificates {
    table: RwLock<BTreeMap<String, Arc<Loaded>>>,
    /// The certificate of a server that has one for everything ([`Certificates::set_only`]).
    only: RwLock<Option<Arc<Loaded>>>,
    hybrid: AtomicU64,
    classical: AtomicU64,
    /// The handshakes of each site (hybrid, classical). A name that is no site is counted in the totals only.
    by_site: Mutex<BTreeMap<String, (u64, u64)>>,
}

impl Certificates {
    #[must_use]
    pub fn new() -> Certificates {
        Certificates::default()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<String, Arc<Loaded>>> {
        self.table.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The certificate that is served for `host` now.
    #[must_use]
    pub fn get(&self, host: &str) -> Option<Arc<Loaded>> {
        self.read().get(host).cloned()
    }

    /// Serves `loaded` for `host` from the next handshake on. Connections that are open keep the certificate they began
    /// with.
    pub fn set(&self, host: &str, loaded: Loaded) {
        self.table.write().unwrap_or_else(std::sync::PoisonError::into_inner).insert(host.to_string(), Arc::new(loaded));
    }

    /// Serves `loaded` for every client that asks for a name that is not in the table, or for none (an address has no name in the handshake).
    /// This is for a server with one certificate for all it serves; the client checks the name. Connections that are open keep the certificate they began with.
    pub fn set_only(&self, loaded: Loaded) {
        *self.only.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(loaded));
    }

    /// The certificate of [`Certificates::set_only`].
    #[must_use]
    pub fn only(&self) -> Option<Arc<Loaded>> {
        self.only.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Serves no certificate for `host` any more (the site is gone).
    pub fn remove(&self, host: &str) {
        self.table.write().unwrap_or_else(std::sync::PoisonError::into_inner).remove(host);
        self.by_site.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(host);
    }

    /// The hosts that have a certificate.
    #[must_use]
    pub fn hosts(&self) -> Vec<String> {
        self.read().keys().cloned().collect()
    }

    /// The handshakes that ended with a hybrid group and with a classical group, since the start, for all sites.
    #[must_use]
    pub fn handshakes_total(&self) -> (u64, u64) {
        (self.hybrid.load(Ordering::Relaxed), self.classical.load(Ordering::Relaxed))
    }

    /// The same for one site.
    #[must_use]
    pub fn handshakes(&self, host: &str) -> (u64, u64) {
        self.by_site.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(host).copied().unwrap_or((0, 0))
    }

    fn count(&self, host: Option<&str>, group: Option<u16>) {
        let post_quantum = group.is_some_and(is_post_quantum);
        let counter = if post_quantum { &self.hybrid } else { &self.classical };
        counter.fetch_add(1, Ordering::Relaxed);
        if let Some(host) = host.filter(|host| self.read().contains_key(*host)) {
            let mut by_site = self.by_site.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = by_site.entry(host.to_string()).or_insert((0, 0));
            if post_quantum {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
    }
}

impl ResolvesServerCert for Certificates {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let named = hello.server_name().map(str::to_ascii_lowercase).and_then(|name| self.get(&name).map(|loaded| (name, loaded)));
        match named {
            // A certificate of the table is never served for a name it does not name, whatever the table says.
            Some((name, loaded)) => loaded.names_host(&name).then(|| Arc::clone(&loaded.key)),
            None => self.only().map(|loaded| Arc::clone(&loaded.key)),
        }
    }
}

/// The DNS names of the leaf certificate of a chain, whether or not the certificate is still valid.
#[must_use]
pub fn leaf_names(chain_pem: &[u8]) -> Vec<String> {
    CertificateDer::pem_slice_iter(chain_pem).next().and_then(Result::ok).and_then(|leaf| der::facts(&leaf)).map(|facts| facts.names).unwrap_or_default()
}

/// The settings of the TLS server, shared by every connection: what the programs hold, so that only this crate
/// names the TLS crates.
pub type TlsConfig = Arc<Servers>;

/// The two ways a connection may be served.
///
/// The TLS layer takes the group that comes first in the list of the client, so a client that lists a classical group
/// before a hybrid group would get the classical one from a server that knows both. The hybrid groups are therefore
/// kept apart: the first message of the client is read, and a client that lists a hybrid group is served by `hybrid`,
/// which knows no other group.
pub struct Servers {
    hybrid: Arc<ServerConfig>,
    classical: Option<Arc<ServerConfig>>,
    others: Option<(Picks, TlsConfig)>,
}

/// Says of the name that a client asks for (SNI, in lower case; `None` for a client that names none) whether other settings serve it.
pub type Picks = Arc<dyn Fn(Option<&str>) -> bool + Send + Sync>;

fn server_for(provider: CryptoProvider, certificates: &Arc<Certificates>) -> Result<Arc<ServerConfig>, Refused> {
    let builder = ServerConfig::builder_with_provider(Arc::new(provider)).with_protocol_versions(&[&rustls::version::TLS13]).map_err(|error| refused("tls-setup", format!("the TLS provider does not take TLS 1.3: {error}")))?;
    let mut config = builder.with_no_client_auth().with_cert_resolver(Arc::clone(certificates) as Arc<dyn ResolvesServerCert>);
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.session_storage = rustls::server::ServerSessionMemoryCache::new(SESSION_CACHE);
    Ok(Arc::new(config))
}

/// The sessions that one server config keeps for TLS 1.3 resumption (a new connection gets two tickets; a ticket names a session here, and a
/// session is resumed for the name of the handshake it was made for only). rustls keeps 256 unless told otherwise, which a site runs past
/// with about a hundred visitors; an entry is a few hundred bytes, so this is a few MiB for each config at most. A resumed handshake still
/// does the hybrid key exchange (psk_dhe_ke): it saves the signature and the certificate, not the ML-KEM part.
pub const SESSION_CACHE: usize = 16_384;

/// A TLS 1.3 server over `certificates`, offering HTTP/1.1 only.
///
/// # Errors
///
/// A refusal if the provider does not take the setup, which a test of every build would have shown.
pub fn server_config(certificates: Arc<Certificates>, policy: Policy) -> Result<TlsConfig, Refused> {
    let hybrid = server_for(rustls_rustcrypto::provider_post_quantum_only(), &certificates)?;
    let classical = match policy {
        Policy::Hybrid => Some(server_for(rustls_rustcrypto::provider(), &certificates)?),
        Policy::PostQuantumOnly => None,
    };
    Ok(Arc::new(Servers { hybrid, classical, others: None }))
}

impl Servers {
    fn with(&self, change: impl Fn(&mut ServerConfig)) -> Servers {
        let changed = |config: &Arc<ServerConfig>| {
            let mut config = ServerConfig::clone(config);
            change(&mut config);
            Arc::new(config)
        };
        Servers { hybrid: changed(&self.hybrid), classical: self.classical.as_ref().map(changed), others: self.others.clone() }
    }

    /// The same servers offering these application protocols, the one they like best first ([`TlsStream::protocol`] says which it became).
    #[must_use]
    pub fn speaking(&self, protocols: &[&[u8]]) -> Servers {
        self.with(|config| config.alpn_protocols = protocols.iter().map(|name| name.to_vec()).collect())
    }

    /// The same servers, which know a client who comes back by a ticket that he holds, sealed by `ticketer`, and keep no list of sessions. Data
    /// in his first message is not taken: whoever records it could send it twice.
    #[must_use]
    pub fn with_tickets(&self, ticketer: &Arc<dyn ProducesTickets>) -> Servers {
        self.with(|config| {
            config.session_storage = Arc::new(NoServerSessionStorage {});
            config.ticketer = Arc::clone(ticketer);
            config.max_early_data_size = 0;
        })
    }

    /// The same servers, and `others` for each client whose name `picks` says yes to. It is asked in every handshake, so a change holds for the
    /// next connection.
    #[must_use]
    pub fn or(&self, picks: Picks, others: TlsConfig) -> Servers {
        Servers { others: Some((picks, others)), ..self.with(|_| {}) }
    }

    /// The config that serves the client that said `hello`.
    fn choose_for(&self, hello: &ClientHello<'_>) -> Arc<ServerConfig> {
        let groups: Vec<u16> = hello.named_groups().unwrap_or_default().iter().map(|group| u16::from(*group)).collect();
        let name = hello.server_name().map(str::to_ascii_lowercase);
        match &self.others {
            Some((picks, others)) if picks(name.as_deref()) => others.choose(&groups),
            _ => self.choose(&groups),
        }
    }

    /// The config that serves a client with these groups.
    fn choose(&self, groups: &[u16]) -> Arc<ServerConfig> {
        match &self.classical {
            Some(classical) if !groups.iter().any(|group| is_post_quantum(*group)) => Arc::clone(classical),
            // A client that lists none of them is refused here: the TLS layer finds no group in common.
            _ => Arc::clone(&self.hybrid),
        }
    }
}

/// One TLS connection. The handshake is done when this exists.
pub struct TlsStream {
    conn: ServerConnection,
    sock: TcpStream,
    group: Option<u16>,
    server_name: Option<String>,
    /// While [`Wire::write_all_by`] runs: the time of one write to the socket, and the end of them all.
    pace: Option<(Duration, Instant)>,
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the deadline passed")
}

/// A socket error, with the two ways a timeout shows (the kind differs between systems) made one.
fn socket(error: io::Error) -> io::Error {
    if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
        timed_out()
    } else {
        error
    }
}

fn left(deadline: Instant) -> io::Result<Duration> {
    deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(timed_out)
}

/// Sends the alert that says why a connection is refused, and gives the error to return.
fn refuse(sock: &mut TcpStream, mut alert: AcceptedAlert, error: rustls::Error) -> io::Error {
    let _ = sock.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = alert.write(sock);
    io::Error::new(io::ErrorKind::InvalidData, error)
}

impl TlsStream {
    /// Runs the handshake on `sock`, which is done by `deadline` or the connection is given up. A handshake that
    /// ends is counted in `certificates` by its key exchange.
    ///
    /// # Errors
    ///
    /// The IO error of the socket, a timeout, or the error of the TLS layer (an alert is sent first).
    pub fn accept(config: &TlsConfig, certificates: &Certificates, mut sock: TcpStream, deadline: Instant) -> io::Result<TlsStream> {
        let mut conn = Self::first_message(config, &mut sock, deadline)?;
        loop {
            while conn.wants_write() {
                sock.set_write_timeout(Some(left(deadline)?))?;
                conn.write_tls(&mut sock).map_err(socket)?;
            }
            if !conn.is_handshaking() {
                break;
            }
            sock.set_read_timeout(Some(left(deadline)?))?;
            match conn.read_tls(&mut sock) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(socket(error)),
            }
            if let Err(error) = conn.process_new_packets() {
                // The alert that says why goes out before the connection is given up.
                let _ = sock.set_write_timeout(Some(Duration::from_secs(1)));
                while conn.wants_write() {
                    if conn.write_tls(&mut sock).is_err() {
                        break;
                    }
                }
                return Err(io::Error::new(io::ErrorKind::InvalidData, error));
            }
        }
        let group = conn.negotiated_key_exchange_group().map(|group| u16::from(group.name()));
        let server_name = conn.server_name().map(str::to_ascii_lowercase);
        certificates.count(server_name.as_deref(), group);
        Ok(TlsStream { conn, sock, group, server_name, pace: None })
    }

    /// Reads the first message of the client, chooses the config by the groups it lists, and gives the connection
    /// that has taken that message.
    fn first_message(config: &TlsConfig, sock: &mut TcpStream, deadline: Instant) -> io::Result<ServerConnection> {
        let mut acceptor = Acceptor::default();
        loop {
            sock.set_read_timeout(Some(left(deadline)?))?;
            match acceptor.read_tls(sock) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(socket(error)),
            }
            match acceptor.accept() {
                Ok(None) => {}
                Ok(Some(accepted)) => {
                    let chosen = config.choose_for(&accepted.client_hello());
                    return match accepted.into_connection(chosen) {
                        Ok(conn) => Ok(conn),
                        Err((error, alert)) => Err(refuse(sock, alert, error)),
                    };
                }
                Err((error, alert)) => return Err(refuse(sock, alert, error)),
            }
        }
    }

    /// The name the client asked for (SNI), in lower case: the site this connection is for.
    #[must_use]
    pub fn server_name(&self) -> Option<&str> {
        self.server_name.as_deref()
    }

    /// The application protocol that the client chose of the ones the server offered; `None` when he named none.
    #[must_use]
    pub fn protocol(&self) -> Option<&[u8]> {
        self.conn.alpn_protocol()
    }

    /// The code point of the key exchange group of this connection.
    #[must_use]
    pub fn group(&self) -> Option<u16> {
        self.group
    }

    /// The socket, for timeouts and the peer's address.
    #[must_use]
    pub fn socket(&self) -> &TcpStream {
        &self.sock
    }

    /// Reads at least one byte of the plain text, or returns 0 at the end; nothing waits past `deadline`.
    ///
    /// # Errors
    ///
    /// The IO error of the socket, a timeout, or the TLS layer's.
    pub fn read_by(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        loop {
            match self.conn.reader().read(buf) {
                Ok(count) => return Ok(count),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                // The client closed the socket without the closing message: the end of what it said.
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(error) => return Err(error),
            }
            self.sock.set_read_timeout(Some(left(deadline)?))?;
            match self.conn.read_tls(&mut self.sock) {
                Ok(0) => return Ok(0),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(socket(error)),
            }
            self.conn.process_new_packets().map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            // A key update or a ticket may want to be written.
            self.flush_tls()?;
        }
    }

    fn flush_tls(&mut self) -> io::Result<()> {
        while self.conn.wants_write() {
            if let Some((each, deadline)) = self.pace {
                self.sock.set_write_timeout(Some(left(deadline)?.min(each)))?;
            }
            self.conn.write_tls(&mut self.sock).map_err(socket)?;
        }
        Ok(())
    }

    /// Says goodbye (the closing message) and closes the sending side.
    pub fn finish(&mut self) {
        self.conn.send_close_notify();
        let _ = self.flush_tls();
        let _ = self.sock.shutdown(Shutdown::Write);
    }
}

impl Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let count = self.conn.writer().write(buf)?;
            self.flush_tls()?;
            if count > 0 {
                return Ok(count);
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.conn.writer().flush()?;
        self.flush_tls()?;
        self.sock.flush()
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
