//! The certificate of a server, as far as a person decides about it.

use azul_crypto::hash::sha256_parts;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

/// The most bytes that a certificate for remote desktop has: the ones that Windows makes are below 1 KiB.
pub const MOST_CERTIFICATE: usize = 16 * 1024;

/// The certificate that a server showed, and the two dates that stand in it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Facts", into = "Facts")]
pub struct Certificate {
    der: Vec<u8>,
    /// Seconds since 1970.
    pub not_before: u64,
    /// Seconds since 1970. Windows makes a new certificate about every six months.
    pub not_after: u64,
}

/// A certificate in a line: the bytes as base64.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Facts {
    der: String,
    not_before: u64,
    not_after: u64,
}

impl TryFrom<Facts> for Certificate {
    type Error = &'static str;

    fn try_from(facts: Facts) -> Result<Certificate, &'static str> {
        let der = STANDARD.decode(facts.der).map_err(|_| "a certificate that is no base64")?;
        Certificate::new(der, facts.not_before, facts.not_after).ok_or("an empty certificate, or a huge one")
    }
}

impl From<Certificate> for Facts {
    fn from(certificate: Certificate) -> Facts {
        Facts { der: STANDARD.encode(certificate.der), not_before: certificate.not_before, not_after: certificate.not_after }
    }
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certificate").field("fingerprint", &self.fingerprint()).finish_non_exhaustive()
    }
}

impl Certificate {
    /// `None` for no bytes at all and for more than 16 KiB.
    #[must_use]
    pub fn new(der: Vec<u8>, not_before: u64, not_after: u64) -> Option<Certificate> {
        (!der.is_empty() && der.len() <= MOST_CERTIFICATE).then_some(Certificate { der, not_before, not_after })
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

    /// See [`fingerprint`].
    #[must_use]
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.der)
    }
}

/// The SHA-256 of a certificate in groups of four signs, for example `3F2A 90C1 ...`, as a person can compare it.
#[must_use]
pub fn fingerprint(der: &[u8]) -> String {
    let signs: Vec<String> = sha256_parts(&[der]).chunks(2).map(|two| two.iter().map(|byte| format!("{byte:02X}")).collect()).collect();
    signs.join(" ")
}

/// How the keys of the connection were agreed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Exchange {
    /// With a post-quantum part: who records the connection today cannot read it with a quantum computer later.
    Hybrid,
    /// Without one, as every Windows server up to 2025 does it for remote desktop.
    Classical,
}

#[cfg(test)]
#[path = "certificate_test.rs"]
mod tests;
