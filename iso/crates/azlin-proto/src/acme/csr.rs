//! PKCS#10 certificate requests (RFC 2986) as far as the token server must read them: the public
//! key and the DNS names. A node publishes its request in `tls_requests`; the server checks the
//! names against the node's signed rows before it orders anything, and the CA checks the request's
//! own signature (proof that the node holds the key).

use crate::der::{expect, items, pem_blocks, tlv, whole};

/// The longest request read (a P-384 request with a few names is under 1 KiB).
pub const MAX_CSR_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(8 * 1024);
/// The most names one request may ask for.
pub const MAX_NAMES: usize = 16;

/// id-ecPublicKey (1.2.840.10045.2.1).
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
/// prime256v1 (1.2.840.10045.3.1.7).
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
/// secp384r1 (1.3.132.0.34).
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
/// extensionRequest (1.2.840.113549.1.9.14).
const OID_EXTENSION_REQUEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x0e];
/// subjectAltName (2.5.29.17).
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];

/// What a request says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Csr {
    /// The request as sent to the CA's finalize URL.
    pub der: Vec<u8>,
    /// The SubjectPublicKeyInfo, whole: compared with the issued certificate's.
    pub spki: Vec<u8>,
    /// The uncompressed P-256 point (`0x04 || x || y`); none for any other key type.
    pub p256: Option<Vec<u8>>,
    /// The uncompressed P-384 point (`0x04 || x || y`); none for any other key type.
    pub p384: Option<Vec<u8>>,
    /// The dNSName entries of its subjectAltName, lower case, in order.
    pub names: Vec<String>,
    /// subjectAltName entries of other kinds (IP addresses, URIs, ...): a node never asks for one.
    pub other_names: usize,
}

impl Csr {
    /// The first `CERTIFICATE REQUEST` block of `pem`.
    pub fn from_pem(pem: &str) -> Result<Csr, String> {
        let blocks = pem_blocks(pem, "CERTIFICATE REQUEST")
            .ok_or_else(|| "the request is not PEM".to_string())?;
        let der = blocks
            .into_iter()
            .next()
            .ok_or_else(|| "no CERTIFICATE REQUEST block".to_string())?;
        Csr::from_der(&der)
    }

    pub fn from_der(der: &[u8]) -> Result<Csr, String> {
        if der.len() > MAX_CSR_BYTES.to_usize() {
            return Err(format!(
                "a request is at most {MAX_CSR_BYTES} bytes",
                MAX_CSR_BYTES = MAX_CSR_BYTES.get()
            ));
        }
        parse(der).ok_or_else(|| "the request is not a PKCS#10 request".to_string())
    }

    /// Hex SHA-256 of [`Csr::spki`]: how rows name the key without carrying it.
    pub fn key_sha256(&self) -> String {
        crate::hex(&crate::sha256(&self.spki))
    }

    /// A request the token server orders for: a P-384 key (or P-256, which nodes made before
    /// 2026-12-22), DNS names only, exactly `expected`
    /// (order and case do not matter).
    pub fn check(&self, expected: &[String]) -> Result<(), String> {
        if self.p384.is_none() && self.p256.is_none() {
            return Err("the request's key is neither ECDSA P-384 nor P-256".into());
        }
        if self.other_names > 0 {
            return Err("the request asks for names that are not DNS names".into());
        }
        let mut want: Vec<String> = expected.iter().map(|n| n.to_ascii_lowercase()).collect();
        want.sort();
        want.dedup();
        let mut got = self.names.clone();
        got.sort();
        got.dedup();
        if want.is_empty() || got != want {
            return Err(format!(
                "the request names {} where {} were expected",
                if got.is_empty() {
                    "nothing".to_string()
                } else {
                    got.join(", ")
                },
                want.join(", ")
            ));
        }
        Ok(())
    }
}

fn parse(der: &[u8]) -> Option<Csr> {
    let (len, req) = expect(der, 0x30)?; // CertificationRequest
    if len != der.len() {
        return None;
    }
    let (_, info) = expect(req, 0x30)?; // CertificationRequestInfo
    let (v, _) = expect(info, 0x02)?; // version
    let rest = info.get(v..)?;
    let (s, _) = expect(rest, 0x30)?; // subject
    let rest = rest.get(s..)?;
    let spki = whole(rest)?;
    let (k, spki_body) = expect(rest, 0x30)?;
    let p256 = ec_point(spki_body, OID_P256, 65);
    let p384 = ec_point(spki_body, OID_P384, 97);
    let rest = rest.get(k..)?;
    let mut names = Vec::new();
    let mut other_names = 0usize;
    // [0] attributes; rcgen and openssl always write it, an empty one is fine
    if let Some((_, attrs)) = expect(rest, 0xa0) {
        for attr in items(attrs)? {
            let (_, attr) = expect(attr, 0x30)?;
            let (o, oid) = expect(attr, 0x06)?;
            if oid != OID_EXTENSION_REQUEST {
                continue;
            }
            let (_, values) = expect(attr.get(o..)?, 0x31)?; // SET OF Extensions
            for exts in items(values)? {
                let (_, exts) = expect(exts, 0x30)?;
                for ext in items(exts)? {
                    let (_, ext) = expect(ext, 0x30)?;
                    let (o, oid) = expect(ext, 0x06)?;
                    if oid != OID_SAN {
                        continue;
                    }
                    let mut tail = ext.get(o..)?;
                    // critical BOOLEAN DEFAULT FALSE
                    if tail.first() == Some(&0x01) {
                        let (b, _) = tlv(tail)?;
                        tail = tail.get(b..)?;
                    }
                    let (_, octets) = expect(tail, 0x04)?;
                    let (_, general_names) = expect(octets, 0x30)?;
                    for gn in items(general_names)? {
                        let (_, value) = tlv(gn)?;
                        // dNSName [2] IMPLICIT IA5String
                        if gn.first() == Some(&0x82) {
                            let name = std::str::from_utf8(value).ok()?;
                            if !name.is_ascii() {
                                return None;
                            }
                            names.push(name.to_ascii_lowercase());
                        } else {
                            other_names = other_names.saturating_add(1);
                        }
                        if names.len().saturating_add(other_names) > MAX_NAMES {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(Csr {
        der: der.to_vec(),
        spki: spki.to_vec(),
        p256,
        p384,
        names,
        other_names,
    })
}

/// The point (`len` bytes) of the contents of an EC SubjectPublicKeyInfo on the curve `on`
/// (`AlgorithmIdentifier`, then the BIT STRING with no unused bits and an uncompressed point).
fn ec_point(spki_body: &[u8], on: &[u8], len: usize) -> Option<Vec<u8>> {
    let (a, alg) = expect(spki_body, 0x30)?;
    let (o, oid) = expect(alg, 0x06)?;
    let (_, curve) = expect(alg.get(o..)?, 0x06)?;
    if oid != OID_EC_PUBLIC_KEY || curve != on {
        return None;
    }
    let (_, bits) = expect(spki_body.get(a..)?, 0x03)?;
    let point = bits.strip_prefix(&[0u8])?;
    (point.len() == len && point.first() == Some(&4)).then(|| point.to_vec())
}
