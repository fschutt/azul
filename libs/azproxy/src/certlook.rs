//! The certificate a visitor is shown: one TLS handshake with one server for one host, and nothing asked after it. The servers
//! say of themselves whether a site "serves", and one that holds any file says so; what a browser makes of that file is only
//! seen in the handshake.
//!
//! The verdict is the one of the Mozilla roots and the host name, as in a browser. The verifier here writes down the certificate
//! that came and gives that verdict on: a certificate that is not good ends the handshake, as it does everywhere else.

use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        WebPkiServerVerifier,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme,
};

use crate::der;

/// How long one look may take, from the connection to the end of the handshake.
pub const WAIT: Duration = Duration::from_secs(10);

/// What a server showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Who issued it, as the certificate says it; plain text, at most 64 characters.
    pub issuer: String,
    /// It is its own issuer.
    pub own: bool,
    /// Browsers trust it for the host.
    pub trusted: bool,
    /// The end of it, in seconds since 1970.
    pub not_after: u64,
}

/// The verifier: the one of rustls, and a note of what it saw.
#[derive(Debug)]
struct Witness {
    inner: Arc<WebPkiServerVerifier>,
    seen: Mutex<Option<(Vec<u8>, bool)>>,
}

impl ServerCertVerifier for Witness {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, intermediates: &[CertificateDer<'_>], server_name: &ServerName<'_>, ocsp_response: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let verdict = self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now);
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some((end_entity.as_ref().to_vec(), verdict.is_ok()));
        verdict
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// A connection with one end for all of it: a server that sends a byte now and then does not hold the look.
struct Timed {
    socket: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<Duration> {
        self.until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::ErrorKind::TimedOut.into())
    }
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.left()?))?;
        self.socket.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.left()?))?;
        self.socket.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

/// The roots that browsers trust (Mozilla's list, as the other programs of the tree carry it).
#[must_use]
pub fn browser_roots() -> RootCertStore {
    RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }
}

/// Whether browsers trust this chain (the leaf first) for `host` at the time `now`.
#[must_use]
pub fn trusted(chain: &[CertificateDer<'_>], host: &str, roots: RootCertStore, now: u64) -> bool {
    let (Some((leaf, rest)), Ok(name)) = (chain.split_first(), ServerName::try_from(host.to_string())) else { return false };
    let Ok(verifier) = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(azlin_tls::strict_provider())).build() else { return false };
    verifier.verify_server_cert(leaf, rest, &name, &[], UnixTime::since_unix_epoch(Duration::from_secs(now))).is_ok()
}

/// Shakes hands with `address` for `host` and says what was shown. `Ok(None)`: something answers there and showed no certificate
/// for the host (it is no TLS server, or it has none for this name).
///
/// # Errors
///
/// A usage failure (64) for a name that is no host; (75, `no-answer`) when nothing takes the connection.
pub fn shown(host: &str, address: SocketAddr, roots: RootCertStore, wait: Duration) -> Result<Option<Shown>, Failure> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| Failure::usage(format!("{host:?} is not a host name")))?;
    let failed = |error: &dyn std::fmt::Display| Failure::new(exit::FAILED, "tls", format!("the TLS client was not made: {error}"));
    // the hybrid groups only, as every client of the tree: azproxy offers them
    let provider = Arc::new(azlin_tls::strict_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).build().map_err(|error| failed(&error))?;
    let witness = Arc::new(Witness { inner, seen: Mutex::new(None) });
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| failed(&error))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::<Witness>::clone(&witness))
        .with_no_client_auth();
    let mut connection = ClientConnection::new(Arc::new(config), name).map_err(|error| failed(&error))?;
    let no_answer = |error: std::io::Error| Failure::new(exit::TRY_LATER, "no-answer", format!("nothing answers on {address}: {error}"));
    let until = Instant::now() + wait;
    let mut socket = Timed { socket: TcpStream::connect_timeout(&address, wait).map_err(no_answer)?, until };
    let mut finished = true;
    while connection.is_handshaking() {
        if connection.complete_io(&mut socket).is_err() {
            finished = false;
            break;
        }
    }
    let seen = witness.seen.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some((leaf, good)) = seen else { return Ok(None) };
    // a certificate that this reader cannot read is still one that was shown
    let (issuer, own) = der::issuer(&leaf).unwrap_or_default();
    // the server must also prove that it holds the key: the handshake goes to its end
    Ok(Some(Shown { issuer, own, trusted: good && finished, not_after: der::facts(&leaf).map_or(0, |facts| facts.not_after) }))
}

#[cfg(test)]
#[path = "certlook_test.rs"]
mod tests;
