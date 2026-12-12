//! Known-answer vectors, from public sources, with the source named per vector.
//!
//! The data file `vectors/kat.txt` holds blocks of `[name] source` followed by `key=hex` lines.
//! Where each block comes from (the `source` line says it again):
//!
//! * X25519: RFC 7748 section 6.1. Ed25519: RFC 8032 section 7.1 tests 1 to 3.
//! * SHA-256, SHA-384, SHA-512, SHA3-512: the "abc" and empty-message digests (FIPS 180-4 and
//!   FIPS 202), computed with Python `hashlib`.
//! * HKDF-SHA-512 and HMAC: RFC 5869 and RFC 4231 inputs; the SHA-512 outputs are computed with
//!   an independent implementation (Python `hmac`).
//! * XChaCha20-Poly1305: the inputs of draft-irtf-cfrg-xchacha-03 appendix A.3.1; the output is
//!   re-derived with HChaCha20 and RFC 8439 ChaCha20-Poly1305 (OpenSSL via the Python
//!   `cryptography` package) and checked against the published prefix.
//! * AES-256-GCM: test case 16 of the GCM specification (McGrew and Viega), checked with OpenSSL.
//! * P-384 ECDH: Wycheproof `ecdh_secp384r1_test.json` (valid cases and invalid public points).
//! * ML-KEM-768 / 1024: NIST ACVP-Server FIPS 203 `keyGen` and `encapDecap` (encapsulation).
//! * ML-DSA-65 / 87: NIST ACVP-Server FIPS 204 `keyGen` and `sigVer` (external, pure, with context).
//! * SLH-DSA-SHAKE-256s: NIST ACVP-Server FIPS 205 `keyGen` and `sigVer` (external, pure).
//! * PKCE: RFC 7636 appendix B.
//!
//! The Argon2id vector (RFC 9106 section 5.3) and the sealed-envelope vectors are inline in the
//! tests. [`Kat`] is public so another crate can run the same vectors against its own binding.

use std::collections::HashMap;

/// One block of the data file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kat {
    pub name: String,
    pub source: String,
    fields: HashMap<String, String>,
}

impl Kat {
    /// A field as text.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    /// A field decoded from hexadecimal. `None` when the field is missing or not hex.
    #[must_use]
    pub fn bytes(&self, key: &str) -> Option<Vec<u8>> {
        decode_hex(self.text(key)?)
    }
}

/// The data file.
pub static KAT_DATA: &str = include_str!("../vectors/kat.txt");

/// Parses the blocks of a data file.
#[must_use]
pub fn parse(data: &str) -> Vec<Kat> {
    let mut out: Vec<Kat> = Vec::new();
    for line in data.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix('[') {
            if let Some((name, source)) = rest.split_once("] ") {
                out.push(Kat { name: name.to_string(), source: source.to_string(), fields: HashMap::new() });
            }
        } else if let Some((key, value)) = line.split_once('=') {
            if let Some(last) = out.last_mut() {
                last.fields.insert(key.to_string(), value.to_string());
            }
        }
    }
    out
}

/// Every vector of the built-in data file.
#[must_use]
pub fn all() -> Vec<Kat> {
    parse(KAT_DATA)
}

/// The vectors whose name starts with `prefix`.
#[must_use]
pub fn with_prefix(prefix: &str) -> Vec<Kat> {
    all().into_iter().filter(|k| k.name.starts_with(prefix)).collect()
}

/// Hexadecimal (either case) to bytes. `None` for an odd length or a non-hex digit.
#[must_use]
pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    bytes.chunks(2).map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?)).collect()
}

/// Bytes to lowercase hexadecimal.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    out
}

#[cfg(test)]
#[path = "vectors_test.rs"]
mod vectors_test;
