//! Keys and sealing (§4.7, §4.9).
//!
//! - A node's 32-byte seed yields its Ed25519 identity (internal mTLS, signatures) and its X25519 box key
//!   (receives the sealed block key).
//! - A block has an X25519 key; secrets in Turso are sealed to its public half (libsodium sealed boxes).
//! - Release signing is Ed25519 over `SHA256SUMS`.

use crypto_box::aead::rand_core::{CryptoRng, RngCore};
use ed25519_dalek::{Signer, Verifier};
use serde::{Deserialize, Serialize};

use crate::{b64, b64_decode, random_bytes};

/// `rand_core 0.6` adapter over the OS random source, for the `crypto_box` API.
pub struct SysRng;

impl RngCore for SysRng {
    fn next_u32(&mut self) -> u32 {
        let mut b = [0u8; 4];
        random_bytes(&mut b);
        u32::from_le_bytes(b)
    }
    fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        random_bytes(&mut b);
        u64::from_le_bytes(b)
    }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        random_bytes(dest)
    }
    fn try_fill_bytes(
        &mut self,
        dest: &mut [u8],
    ) -> Result<(), crypto_box::aead::rand_core::Error> {
        random_bytes(dest);
        Ok(())
    }
}
impl CryptoRng for SysRng {}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("bad key encoding")]
    Encoding,
    #[error("bad key length: {0} bytes")]
    Length(usize),
    #[error("sealed box could not be opened")]
    Unseal,
    #[error("bad signature")]
    Signature,
}

/// 32 random bytes, the root of a node's identity. Never in the image (D3).
#[derive(Clone, Serialize, Deserialize)]
pub struct Seed(#[serde(with = "serde_b64")] pub [u8; 32]);

impl std::fmt::Debug for Seed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seed(..)")
    }
}

impl Seed {
    pub fn generate() -> Self {
        let mut b = [0u8; 32];
        random_bytes(&mut b);
        Seed(b)
    }

    pub fn from_b64(s: &str) -> Result<Self, KeyError> {
        let s = s.strip_prefix("base64:").unwrap_or(s);
        let v = b64_decode(s).ok_or(KeyError::Encoding)?;
        Ok(Seed(
            v.try_into()
                .map_err(|v: Vec<u8>| KeyError::Length(v.len()))?,
        ))
    }

    pub fn to_b64(&self) -> String {
        format!("base64:{}", b64(&self.0))
    }

    /// The Ed25519 identity derived from the seed.
    pub fn identity(&self) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&blake3::derive_key(
            "azlin node identity v1",
            &self.0,
        ))
    }

    /// The X25519 box key derived from the seed (unseals the block key).
    pub fn box_secret(&self) -> crypto_box::SecretKey {
        crypto_box::SecretKey::from_bytes(blake3::derive_key("azlin node box v1", &self.0))
    }

    /// Both public halves as stored in `nodes` (`sign_pubkey`, `box_pubkey`), base64.
    pub fn public_keys(&self) -> (String, String) {
        (
            b64(self.identity().verifying_key().as_bytes()),
            b64(&self.box_secret().public_key().to_bytes()),
        )
    }
}

/// An X25519 key pair: the block key, or any sealing recipient.
#[derive(Clone)]
pub struct BoxKey(pub crypto_box::SecretKey);

impl BoxKey {
    pub fn generate() -> Self {
        BoxKey(crypto_box::SecretKey::generate(&mut SysRng))
    }
    pub fn from_bytes(b: [u8; 32]) -> Self {
        BoxKey(crypto_box::SecretKey::from_bytes(b))
    }
    pub fn from_b64(s: &str) -> Result<Self, KeyError> {
        Ok(Self::from_bytes(bytes32(s)?))
    }
    pub fn to_b64(&self) -> String {
        b64(&self.0.to_bytes())
    }
    pub fn public_b64(&self) -> String {
        b64(&self.0.public_key().to_bytes())
    }
    pub fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.0.unseal(sealed).map_err(|_| KeyError::Unseal)
    }
    pub fn unseal_b64(&self, sealed: &str) -> Result<Vec<u8>, KeyError> {
        self.unseal(&b64_decode(sealed).ok_or(KeyError::Encoding)?)
    }
}

/// Seals `plaintext` to a base64 X25519 public key (libsodium sealed box: X25519 + XSalsa20-Poly1305).
pub fn seal_to(pubkey_b64: &str, plaintext: &[u8]) -> Result<Vec<u8>, KeyError> {
    let pk = crypto_box::PublicKey::from_bytes(bytes32(pubkey_b64)?);
    pk.seal(&mut SysRng, plaintext)
        .map_err(|_| KeyError::Unseal)
}

/// [`seal_to`] with base64 output, the form stored in Turso.
pub fn seal_to_b64(pubkey_b64: &str, plaintext: &[u8]) -> Result<String, KeyError> {
    seal_to(pubkey_b64, plaintext).map(|v| b64(&v))
}

/// 32 bytes of standard base64 (padding optional, surrounding white space ignored): every key.
pub(crate) fn bytes32(s: &str) -> Result<[u8; 32], KeyError> {
    let v = b64_decode(s.trim()).ok_or(KeyError::Encoding)?;
    v.try_into().map_err(|v: Vec<u8>| KeyError::Length(v.len()))
}

/// Ed25519 helpers for signatures over arbitrary bytes (releases, lockdown requests, recovery keys).
pub mod ed {
    use super::*;

    pub fn signing_key_from_b64(s: &str) -> Result<ed25519_dalek::SigningKey, KeyError> {
        Ok(ed25519_dalek::SigningKey::from_bytes(&bytes32(s)?))
    }

    pub fn verifying_key_from_b64(s: &str) -> Result<ed25519_dalek::VerifyingKey, KeyError> {
        ed25519_dalek::VerifyingKey::from_bytes(&bytes32(s)?).map_err(|_| KeyError::Encoding)
    }

    /// The length of a signature [`sign_b64`] writes: 64 bytes in standard base64 with padding. A
    /// reader that wants only rows of the shape a signer writes (the restore sweep's SQL, X-DELTA-OFFSITE4-1)
    /// takes the length from here, and `a_signature_has_the_length_the_sql_filters_take` holds the two to
    /// one another.
    pub const SIG_B64_LEN: usize = 4 * ed25519_dalek::SIGNATURE_LENGTH.div_ceil(3);

    pub fn sign_b64(key: &ed25519_dalek::SigningKey, msg: &[u8]) -> String {
        b64(&key.sign(msg).to_bytes())
    }

    pub fn verify_b64(pubkey_b64: &str, msg: &[u8], sig_b64: &str) -> Result<(), KeyError> {
        let vk = verifying_key_from_b64(pubkey_b64)?;
        let sig = b64_decode(sig_b64).ok_or(KeyError::Encoding)?;
        let sig = ed25519_dalek::Signature::from_slice(&sig).map_err(|_| KeyError::Encoding)?;
        vk.verify(msg, &sig).map_err(|_| KeyError::Signature)
    }

    /// PKCS#8 v1 DER of an Ed25519 private key (RFC 8410): a fixed prefix plus the 32-byte seed.
    /// The PKCS#8 v1 prefix of an Ed25519 private key (RFC 8410): `302e020100300506032b657004220420`.
    const PKCS8_PREFIX: [u8; 16] = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    /// The SubjectPublicKeyInfo prefix of an Ed25519 public key: `302a300506032b6570032100`.
    const SPKI_PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];

    pub fn pkcs8_der(key: &ed25519_dalek::SigningKey) -> Vec<u8> {
        let mut v = PKCS8_PREFIX.to_vec();
        v.extend_from_slice(key.as_bytes());
        v
    }

    pub fn pkcs8_pem(key: &ed25519_dalek::SigningKey) -> String {
        pem("PRIVATE KEY", &pkcs8_der(key))
    }

    /// SubjectPublicKeyInfo DER of an Ed25519 public key.
    pub fn spki_der(key: &ed25519_dalek::VerifyingKey) -> Vec<u8> {
        let mut v = SPKI_PREFIX.to_vec();
        v.extend_from_slice(key.as_bytes());
        v
    }

    pub fn spki_pem(key: &ed25519_dalek::VerifyingKey) -> String {
        pem("PUBLIC KEY", &spki_der(key))
    }

    pub fn pem(label: &str, der: &[u8]) -> String {
        let body = b64(der);
        // base64 is ASCII, so the lossy form is the text itself
        let lines: Vec<String> = body
            .as_bytes()
            .chunks(64)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            lines.join("\n")
        )
    }
}

mod serde_b64 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("base64:{}", crate::b64(v)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        super::Seed::from_b64(&s)
            .map(|x| x.0)
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_roundtrip() {
        let block = BoxKey::generate();
        let sealed = seal_to_b64(&block.public_b64(), b"secret").unwrap();
        assert_eq!(block.unseal_b64(&sealed).unwrap(), b"secret");
        assert!(BoxKey::generate().unseal_b64(&sealed).is_err());
    }

    /// TESTREVIEW27 (keys.rs:241): each malformed input gets its own error, never a panic or a
    /// key: a sealed box flipped, cut or for another key; base64 that is not; a key of 31 or 33
    /// bytes; a signature of the wrong length, flipped, or under another key.
    #[test]
    fn each_malformed_key_box_or_signature_is_refused_by_its_error() {
        let block = BoxKey::generate();
        let sealed = seal_to(&block.public_b64(), b"secret").unwrap();
        let mut flipped = sealed.clone();
        flipped[sealed.len() / 2] ^= 1;
        assert!(matches!(block.unseal(&flipped), Err(KeyError::Unseal)));
        assert!(matches!(
            block.unseal(&sealed[..sealed.len() - 1]),
            Err(KeyError::Unseal)
        ));
        assert!(matches!(block.unseal(&sealed[..10]), Err(KeyError::Unseal)));
        assert!(matches!(block.unseal(&[]), Err(KeyError::Unseal)));
        assert!(matches!(
            block.unseal_b64("not base64!"),
            Err(KeyError::Encoding)
        ));
        assert!(matches!(
            seal_to("not base64!", b"x"),
            Err(KeyError::Encoding)
        ));
        for n in [31usize, 33] {
            let short = b64(&vec![7u8; n]);
            assert!(
                matches!(Seed::from_b64(&short), Err(KeyError::Length(m)) if m == n),
                "{n}"
            );
            assert!(matches!(BoxKey::from_b64(&short), Err(KeyError::Length(m)) if m == n));
            assert!(matches!(seal_to(&short, b"x"), Err(KeyError::Length(m)) if m == n));
            assert!(matches!(
                ed::verifying_key_from_b64(&short),
                Err(KeyError::Length(m)) if m == n
            ));
        }
        assert!(Seed::from_b64(&format!("base64:{}", b64(&[7u8; 32]))).is_ok());
        let seed = Seed::generate();
        let (pk, _) = seed.public_keys();
        let sig = ed::sign_b64(&seed.identity(), b"hello");
        let raw = b64_decode(&sig).unwrap();
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", &b64(&raw[..63])),
            Err(KeyError::Encoding)
        ));
        let mut long = raw.clone();
        long.push(0);
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", &b64(&long)),
            Err(KeyError::Encoding)
        ));
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", "!!"),
            Err(KeyError::Encoding)
        ));
        let mut bent = raw.clone();
        bent[0] ^= 1;
        assert!(ed::verify_b64(&pk, b"hello", &b64(&bent)).is_err());
        let (other, _) = Seed::generate().public_keys();
        assert!(matches!(
            ed::verify_b64(&other, b"hello", &sig),
            Err(KeyError::Signature)
        ));
        ed::verify_b64(&pk, b"hello", &sig).unwrap();
    }

    #[test]
    fn seed_is_deterministic() {
        let seed = Seed::generate();
        let again = Seed::from_b64(&seed.to_b64()).unwrap();
        assert_eq!(seed.public_keys(), again.public_keys());
        let sig = ed::sign_b64(&seed.identity(), b"hello");
        ed::verify_b64(&seed.public_keys().0, b"hello", &sig).unwrap();
        assert!(ed::verify_b64(&seed.public_keys().0, b"hellO", &sig).is_err());
    }

    /// X-DELTA-OFFSITE4-1: the restore sweep's SQL keeps only a `sig` of the length a signer writes;
    /// the length it names is the one `sign_b64` really produces, for any message.
    #[test]
    fn a_signature_has_the_length_the_sql_filters_take() {
        let seed = Seed::generate();
        for msg in [&b""[..], b"hello", &[7u8; 4096]] {
            assert_eq!(
                ed::sign_b64(&seed.identity(), msg).len(),
                ed::SIG_B64_LEN,
                "a signature over {} bytes",
                msg.len()
            );
        }
    }
}
