//! The TLS connection to the server. Windows makes the certificate for remote desktop itself, so no authority vouches for it. What counts is that it is the
//! one the person said yes to, and that the server holds its key.

use std::sync::{Arc, Mutex, PoisonError};

use azlin_tls_server::der;
use azul_crypto::{hash::sha256_parts, tls::HYBRID_GROUPS};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        Resumption,
    },
    crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, ServerName, UnixTime},
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme,
};

/// The most bytes that a certificate for remote desktop has: the ones that Windows makes are below 1 KiB.
const MOST_CERTIFICATE: usize = 16 * 1024;
const REASON: &str = "Windows offers remote desktop without a hybrid key exchange group";

/// The certificate that a server showed.
#[derive(Clone, PartialEq, Eq)]
pub struct Certificate {
    der: Vec<u8>,
    /// Seconds since 1970.
    pub not_before: u64,
    /// Seconds since 1970. Windows makes a new certificate about every six months.
    pub not_after: u64,
    public_key: Vec<u8>,
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certificate").field("fingerprint", &self.fingerprint()).finish_non_exhaustive()
    }
}

impl Certificate {
    /// `None` for bytes that are no certificate, or that have more than 16 KiB.
    #[must_use]
    pub fn read(der: &[u8]) -> Option<Certificate> {
        if der.len() > MOST_CERTIFICATE {
            return None;
        }
        let facts = der::facts(der)?;
        Some(Certificate { der: der.to_vec(), not_before: facts.not_before, not_after: facts.not_after, public_key: facts.public_key })
    }

    #[must_use]
    pub fn der(&self) -> &[u8] {
        &self.der
    }

    /// The SHA-256 of the certificate.
    #[must_use]
    pub fn hash(&self) -> [u8; 32] {
        sha256_parts(&[&self.der])
    }

    /// The SHA-256 in groups of four signs, for example `3F2A 90C1 ...`, as a person can compare it.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let signs: Vec<String> = self.hash().chunks(2).map(|two| two.iter().map(|byte| format!("{byte:02X}")).collect()).collect();
        signs.join(" ")
    }

    /// The key as the sign-in needs it: the server proves with the password that this key is its own.
    pub(crate) fn public_key(&self) -> &[u8] {
        &self.public_key
    }
}

/// How the keys of the connection were agreed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exchange {
    /// With a post-quantum part: who records the connection today cannot read it with a quantum computer later.
    Hybrid,
    /// Without one, as every Windows server up to 2025 does it for remote desktop.
    Classical,
}

/// Which certificate is good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Good {
    /// Every one: this connection only looks, and no password goes over it.
    Any,
    /// The one with this SHA-256.
    This([u8; 32]),
}

/// Compares the certificate, and keeps it for the person.
#[derive(Debug)]
pub(crate) struct Witness {
    good: Good,
    seen: Mutex<Option<Certificate>>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl Witness {
    pub(crate) fn seen(&self) -> Option<Certificate> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl ServerCertVerifier for Witness {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, _intermediates: &[CertificateDer<'_>], _name: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let Some(certificate) = Certificate::read(end_entity) else { return Err(CertificateError::BadEncoding.into()) };
        let hash = certificate.hash();
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(certificate);
        match self.good {
            Good::Any => Ok(ServerCertVerified::assertion()),
            Good::This(wanted) if wanted == hash => Ok(ServerCertVerified::assertion()),
            Good::This(_) => Err(CertificateError::ApplicationVerificationFailure.into()),
        }
    }

    // The server signs the handshake: a machine that only copied the certificate of another one cannot.
    fn verify_tls12_signature(&self, message: &[u8], certificate: &CertificateDer<'_>, signature: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, certificate, signature, &self.algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], certificate: &CertificateDer<'_>, signature: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The client side of one connection to `host`. `None`: `host` is no name and no address, or the provider cannot be used.
pub(crate) fn connection(host: &str, good: Good) -> Option<(ClientConnection, Arc<Witness>)> {
    let name = ServerName::try_from(host.to_string()).ok()?;
    let rules = azlin_tls::ClientTls::strict().allowing(host, REASON, "set-up over remote desktop", azlin_tls::unix_now()).ok()?;
    let provider = rules.provider_for(host);
    let witness = Arc::new(Witness { good, seen: Mutex::new(None), algorithms: provider.signature_verification_algorithms });
    // TLS 1.2 too: Windows Server 2016 and 2019 have no 1.3
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .ok()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::<Witness>::clone(&witness))
        .with_no_client_auth();
    config.resumption = Resumption::disabled();
    let mut connection = ClientConnection::new(Arc::new(config), name).ok()?;
    // the state machine has a limit of its own for what waits to be sent
    connection.set_buffer_limit(None);
    Some((connection, witness))
}

/// How the keys of `connection` were agreed, once the handshake is over.
pub(crate) fn exchange(connection: &ClientConnection) -> Exchange {
    let group = connection.negotiated_key_exchange_group().map(|group| u16::from(group.name()));
    if group.is_some_and(|group| HYBRID_GROUPS.contains(&group)) {
        Exchange::Hybrid
    } else {
        Exchange::Classical
    }
}

#[cfg(test)]
#[path = "tls_test.rs"]
mod tls_test;
