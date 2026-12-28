//! Which machine answers at an address: `azci join NAME --at IP` for a person who types and cannot type a key of 64 letters. The machine shows its key in
//! the handshake, as every endpoint of iroh does; azci reads it there and hangs up.
//!
//! What is read says who answers. Whether that is the right machine it cannot say, as with a machine that is found on the local network. The person
//! types the id that the serving machine shows for its network, and a person there compares the code of the request.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
};

use azlin_secrets::Zeroizing;
use iroh::EndpointId;
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        AlwaysResolvesClientRawPublicKeys,
    },
    crypto::{verify_tls13_signature_with_raw_key, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    sign::CertifiedKey,
    CertificateError, DigitallySignedStruct, Error, PeerIncompatible, SignatureScheme,
};

use super::{keys::Identity, limits::CONNECT_TIMEOUT, stranger};

/// What stands before the 32 bytes of an Ed25519 key that is sent as a raw public key (RFC 8410).
const BEFORE_THE_KEY: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
/// What stands before the 32 bytes of the secret half in PKCS #8 (RFC 8410).
const BEFORE_THE_SECRET: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];
/// A name for the handshake alone: it stays on this machine and is not looked up.
const NAME: &str = "azci.invalid";

/// Keeps the key that the other side showed, after its signature of the handshake was right.
#[derive(Debug)]
struct Keeps {
    schemes: WebPkiSupportedAlgorithms,
    seen: Mutex<Option<EndpointId>>,
}

fn key_of(certificate: &CertificateDer<'_>) -> Option<EndpointId> {
    let key: [u8; 32] = certificate.as_ref().strip_prefix(BEFORE_THE_KEY.as_slice())?.try_into().ok()?;
    EndpointId::from_bytes(&key).ok()
}

impl ServerCertVerifier for Keeps {
    fn verify_server_cert(&self, shown: &CertificateDer<'_>, more: &[CertificateDer<'_>], _name: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime) -> Result<ServerCertVerified, Error> {
        if !more.is_empty() || key_of(shown).is_none() {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, _message: &[u8], _shown: &CertificateDer<'_>, _signature: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::PeerIncompatible(PeerIncompatible::Tls12NotOffered))
    }

    fn verify_tls13_signature(&self, message: &[u8], shown: &CertificateDer<'_>, signature: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        let valid = verify_tls13_signature_with_raw_key(message, &SubjectPublicKeyInfoDer::from(shown.as_ref()), signature, &self.schemes)?;
        *self.seen.lock().map_err(|_| Error::General("the key was not kept".to_string()))? = key_of(shown);
        Ok(valid)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// A key for this one question: the other side ends a handshake without one. It is not the key of this machine, which only members are told.
fn throwaway() -> Result<Arc<CertifiedKey>, String> {
    let secret = Identity::generate()?.secret;
    let shown = CertificateDer::from([BEFORE_THE_KEY.as_slice(), secret.public().as_bytes()].concat());
    let private = Zeroizing::new([BEFORE_THE_SECRET.as_slice(), &secret.to_bytes()].concat());
    let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(private.as_slice())).map_err(|e| e.to_string())?;
    Ok(Arc::new(CertifiedKey::new(vec![shown], key)))
}

/// The id of the machine that answers at `address`.
///
/// # Errors
///
/// No answer came from there, or one of another program than azci.
pub async fn ask(address: SocketAddr) -> Result<EndpointId, String> {
    let text = |why: &dyn std::fmt::Display| format!("asking {address} who it is: {why}");
    // the strict provider of the tree and the check of Ed25519 of ring, which iroh uses for the same handshake
    let schemes = rustls::crypto::ring::default_provider().signature_verification_algorithms;
    let keeps = Arc::new(Keeps { schemes, seen: Mutex::new(None) });
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(azlin_tls::quic::quic_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| text(&e))?
        .dangerous()
        .with_custom_certificate_verifier(keeps.clone())
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(throwaway()?)));
    tls.alpn_protocols = vec![stranger::ALPN.to_vec()];
    tls.enable_sni = false;
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| text(&e))?;
    let from: IpAddr = if address.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    let endpoint = noq::Endpoint::client(SocketAddr::new(from, 0)).map_err(|e| text(&e))?;
    let connecting = endpoint.connect_with(noq::ClientConfig::new(Arc::new(quic)), address, NAME).map_err(|e| text(&e))?;
    let ended = match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
        Ok(Ok(connection)) => {
            connection.close(0u32.into(), b"");
            "it showed no key".to_string()
        }
        Ok(Err(why)) => why.to_string(),
        Err(_) => format!("no answer within {} seconds. The service of azci has to run there, and its UDP port has to be open for this machine", CONNECT_TIMEOUT.as_secs()),
    };
    let seen = keeps.seen.lock().map_err(|_| text(&"the key was not kept"))?.take();
    seen.ok_or_else(|| text(&ended))
}

#[cfg(test)]
#[path = "dial_ask_test.rs"]
mod tests;
