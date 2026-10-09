//! Internal mTLS (§4.7): self-signed certificates made from each node's Ed25519 key with `rcgen`; both
//! sides pin the peer's public key against the block's `nodes` rows with a custom verifier. No CA.

use std::sync::{Arc, RwLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};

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

/// Minimal DER walk to the SubjectPublicKeyInfo's Ed25519 key of an X.509 certificate.
pub fn ed25519_pubkey_of(cert: &[u8]) -> Option<[u8; 32]> {
    let (_, cert_body) = tlv(cert)?; // Certificate SEQUENCE
    let (_, tbs) = tlv(cert_body)?; // tbsCertificate SEQUENCE
    let mut rest = tbs;
    // optional [0] version
    if rest.first() == Some(&0xa0) {
        let (len, _) = tlv(rest)?;
        rest = &rest[len..];
    }
    for _ in 0..5 {
        // serial, signature, issuer, validity, subject
        let (len, _) = tlv(rest)?;
        rest = &rest[len..];
    }
    let (_, spki) = tlv(rest)?; // SubjectPublicKeyInfo SEQUENCE
    let (alg_len, alg) = tlv(spki)?;
    // AlgorithmIdentifier { OID 1.3.101.112 }
    let (_, oid) = tlv(alg)?;
    if oid != [0x2b, 0x65, 0x70] {
        return None;
    }
    let (_, bits) = tlv(&spki[alg_len..])?; // BIT STRING
    if bits.len() != 33 || bits[0] != 0 {
        return None;
    }
    bits[1..].try_into().ok()
}

/// Parses one TLV: returns `(total length including header, contents)`.
pub(crate) fn tlv(b: &[u8]) -> Option<(usize, &[u8])> {
    if b.len() < 2 {
        return None;
    }
    let (len, hdr) = match b[1] {
        n if n < 0x80 => (n as usize, 2),
        0x81 => (*b.get(2)? as usize, 3),
        0x82 => (u16::from_be_bytes([*b.get(2)?, *b.get(3)?]) as usize, 4),
        _ => return None,
    };
    let end = hdr + len;
    (end <= b.len()).then(|| (end, &b[hdr..end]))
}

/// The set of peer public keys allowed right now (updated on every control poll).
#[derive(Debug, Default)]
pub struct Pins {
    keys: RwLock<Vec<[u8; 32]>>,
}

impl Pins {
    pub fn set(&self, keys: Vec<[u8; 32]>) {
        *self.keys.write().expect("lock") = keys;
    }
    pub fn allows(&self, key: &[u8; 32]) -> bool {
        self.keys.read().expect("lock").iter().any(|k| k == key)
    }
}

#[derive(Debug)]
pub struct PinnedVerifier {
    pub pins: Arc<Pins>,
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

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(end_entity)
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

pub fn server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    pins: Arc<Pins>,
) -> Result<Arc<rustls::ServerConfig>, String> {
    let verifier: Arc<dyn ClientCertVerifier> = PinnedVerifier::new(pins);
    let mut cfg = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

pub fn client_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    pins: Arc<Pins>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    let verifier: Arc<dyn ServerCertVerifier> = PinnedVerifier::new(pins);
    let mut cfg = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        pins.set(vec![id.verifying_key().to_bytes()]);
        assert!(v.check(&cert).is_ok());
    }
}
