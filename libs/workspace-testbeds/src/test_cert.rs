//! A small certificate chain for the tests of TLS: one authority and one certificate for a server on the
//! loopback, made at run time, never kept in a file of the repository.
//!
//! The authority is self-signed and may sign. The server certificate names the hosts it was made for
//! (an address as an IP name, a word as a DNS name), may not sign, and may be used for a TLS server.
//! Both carry the same RSA key, and the signature is RSASSA-PKCS1-v1_5 with SHA-256 (`sha256WithRSAEncryption`),
//! the one the TLS stacks of every system read. The key and the signature come from `azlin-crypto`
//! (`Rs256Key`), so no primitive crate is named here.
//!
//! Known deviations from a real certificate: both are valid from 1 Jan 2020 to 31 Dec 2049 (two UTCTime
//! values, no clock is read), there is no key identifier and no revocation address, and the two
//! certificates share one key. A client that trusts the authority accepts the server certificate; a client
//! that does not trust it refuses the handshake.

use std::{net::IpAddr, sync::Arc};

use azul_crypto::{
    compat::{Rs256Key, RS256_DEFAULT_BITS},
    rng::{OsRng, Rng},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// `sha256WithRSAEncryption` (1.2.840.113549.1.1.11).
static OID_SHA256_RSA: [u8; 11] = [0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
/// `commonName` (2.5.4.3).
static OID_COMMON_NAME: [u8; 5] = [0x06, 0x03, 0x55, 0x04, 0x03];
/// `basicConstraints` (2.5.29.19).
static OID_BASIC_CONSTRAINTS: [u8; 5] = [0x06, 0x03, 0x55, 0x1D, 0x13];
/// `keyUsage` (2.5.29.15).
static OID_KEY_USAGE: [u8; 5] = [0x06, 0x03, 0x55, 0x1D, 0x0F];
/// `subjectAltName` (2.5.29.17).
static OID_SUBJECT_ALT_NAME: [u8; 5] = [0x06, 0x03, 0x55, 0x1D, 0x11];
/// `extKeyUsage` (2.5.29.37).
static OID_EXT_KEY_USAGE: [u8; 5] = [0x06, 0x03, 0x55, 0x1D, 0x25];
/// `serverAuth` (1.3.6.1.5.5.7.3.1).
static OID_SERVER_AUTH: [u8; 10] = [0x06, 0x08, 0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

/// The common name of the authority.
pub const CA_NAME: &str = "Azlin test authority";
/// The common name of the server certificate.
pub const SERVER_NAME: &str = "Azlin test relay";

/// The length of a DER element (X.690 8.1.3).
fn der_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        return vec![u8::try_from(len).unwrap_or(0)];
    }
    let bytes = len.to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count();
    let tail = &bytes[skip..];
    let mut out = vec![0x80 | u8::try_from(tail.len()).unwrap_or(0)];
    out.extend_from_slice(tail);
    out
}

/// One DER element: the tag, the length and the content.
fn element(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_length(content.len()));
    out.extend_from_slice(content);
    out
}

/// A SEQUENCE of already encoded parts.
fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    element(0x30, &parts.concat())
}

fn algorithm() -> Vec<u8> {
    sequence(&[OID_SHA256_RSA.to_vec(), vec![0x05, 0x00]])
}

fn name(common: &str) -> Vec<u8> {
    sequence(&[element(0x31, &sequence(&[OID_COMMON_NAME.to_vec(), element(0x0C, common.as_bytes())]))])
}

fn extension(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut parts = vec![oid.to_vec()];
    if critical {
        parts.push(vec![0x01, 0x01, 0xFF]);
    }
    parts.push(element(0x04, value));
    sequence(&parts)
}

/// The names of a certificate: an address is an IP name, anything else a DNS name.
fn alt_names(hosts: &[&str]) -> Vec<u8> {
    let names: Vec<Vec<u8>> = hosts
        .iter()
        .map(|host| match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) => element(0x87, &v4.octets()),
            Ok(IpAddr::V6(v6)) => element(0x87, &v6.octets()),
            Err(_) => element(0x82, host.as_bytes()),
        })
        .collect();
    sequence(&names)
}

/// The text form of a DER value, wrapped at 64 columns.
fn pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in body.as_bytes().chunks(64) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// A certificate, signed with `key`.
fn certificate(key: &Rs256Key, spki: &[u8], issuer: &str, subject: &str, serial: &[u8], extensions: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let validity = sequence(&[element(0x17, b"200101000000Z"), element(0x17, b"491231235959Z")]);
    let tbs = sequence(&[
        element(0xA0, &element(0x02, &[2])),
        element(0x02, serial),
        algorithm(),
        name(issuer),
        validity,
        name(subject),
        spki.to_vec(),
        element(0xA3, &sequence(extensions)),
    ]);
    let signature = key.sign(&tbs, &mut OsRng).map_err(|e| format!("signing the certificate: {e:?}"))?;
    let mut bits = vec![0u8];
    bits.extend_from_slice(&signature);
    Ok(sequence(&[tbs, algorithm(), element(0x03, &bits)]))
}

/// The authority and the server certificate, and what a TLS stack needs of them.
#[derive(Clone)]
pub struct TestPki {
    /// The authority, DER.
    pub ca_der: Vec<u8>,
    /// The authority as a PEM file: what a system keeps in its store of trusted authorities.
    pub ca_pem: String,
    /// The server certificate, DER.
    pub leaf_der: Vec<u8>,
    /// The server certificate as a PEM file.
    pub leaf_pem: String,
    key_der: Vec<u8>,
}

impl std::fmt::Debug for TestPki {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestPki").field("key", &"***").finish_non_exhaustive()
    }
}

impl TestPki {
    /// A new pair of certificates; the server certificate is for `hosts` (`127.0.0.1`, `localhost`).
    ///
    /// # Errors
    ///
    /// The text of the error when the key cannot be made or a signature fails.
    pub fn new(hosts: &[&str]) -> Result<TestPki, String> {
        let key = Rs256Key::generate(RS256_DEFAULT_BITS, &mut OsRng).map_err(|e| format!("making the key: {e:?}"))?;
        let spki = key.public_spki_der().map_err(|e| format!("the public key: {e:?}"))?;
        let key_der = key.to_pkcs8_der().map_err(|e| format!("the private key: {e:?}"))?.to_vec();
        let mut serial = [0u8; 8];
        OsRng.fill(&mut serial).map_err(|e| format!("random numbers: {e:?}"))?;
        // a positive number that is not zero
        serial[0] = (serial[0] & 0x7F) | 0x01;
        let ca_extensions = [
            extension(&OID_BASIC_CONSTRAINTS, true, &sequence(&[vec![0x01, 0x01, 0xFF]])),
            extension(&OID_KEY_USAGE, true, &[0x03, 0x02, 0x01, 0x06]),
        ];
        let ca_der = certificate(&key, &spki, CA_NAME, CA_NAME, &serial, &ca_extensions)?;
        serial[7] ^= 0x01;
        let leaf_extensions = [
            extension(&OID_BASIC_CONSTRAINTS, true, &sequence(&[])),
            extension(&OID_KEY_USAGE, true, &[0x03, 0x02, 0x05, 0xA0]),
            extension(&OID_EXT_KEY_USAGE, false, &sequence(&[OID_SERVER_AUTH.to_vec()])),
            extension(&OID_SUBJECT_ALT_NAME, false, &alt_names(hosts)),
        ];
        let leaf_der = certificate(&key, &spki, CA_NAME, SERVER_NAME, &serial, &leaf_extensions)?;
        Ok(TestPki { ca_pem: pem("CERTIFICATE", &ca_der), leaf_pem: pem("CERTIFICATE", &leaf_der), ca_der, leaf_der, key_der })
    }

    /// The configuration of a TLS server that shows the server certificate.
    ///
    /// # Errors
    ///
    /// The text of the error when the stack refuses the key or the certificate.
    pub fn server_config(&self) -> Result<Arc<rustls::ServerConfig>, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(self.leaf_der.clone())], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone())))
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(config))
    }

    /// The configuration of a TLS client that trusts the authority and nothing else.
    ///
    /// # Errors
    ///
    /// The text of the error when the stack refuses the authority.
    pub fn client_config(&self) -> Result<Arc<rustls::ClientConfig>, String> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(self.ca_der.clone())).map_err(|e| e.to_string())?;
        client_config_with(roots)
    }
}

/// The configuration of a TLS client that trusts no authority at all: every certificate is refused.
///
/// # Errors
///
/// The text of the error when the stack cannot be set up.
pub fn client_config_trusting_nobody() -> Result<Arc<rustls::ClientConfig>, String> {
    client_config_with(rustls::RootCertStore::empty())
}

fn client_config_with(roots: rustls::RootCertStore) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
#[path = "test_cert_test.rs"]
mod test_cert_test;
