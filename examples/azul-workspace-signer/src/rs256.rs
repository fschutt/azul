//! RS256: RSA PKCS#1 v1.5 over SHA-256. This is the one module of the signer that touches the RSA
//! crate. Domain Connect names no other algorithm, so a provider verifies exactly this. Everything
//! outside this module speaks of an [`Algorithm`] (its two names) and of keys, never of the crate.
//!
//! Sizes: 3072 bits by default, 2048 to 4096 allowed (a size outside is refused with a message,
//! not cut). Whether Cloudflare and GoDaddy accept 3072 or 4096 is not documented by them; the
//! README says so. A provider that reads only 2048 needs `--bits 2048`, and nothing else changes.
//!
//! The signature is deterministic (PKCS#1 v1.5 has no salt), so a fixed key and a fixed message
//! give fixed bytes: the test vector of the design agent pins that. The signing call still gets a
//! random source, because that turns on the blinding of the RSA operation (RUSTSEC-2023-0071, the
//! timing leak of the `rsa` crate, is not fixed upstream; blinding is what the crate offers).

use std::fmt;

use rsa::{
    pkcs1v15::{Signature, SigningKey, VerifyingKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey},
    rand_core::{CryptoRng, Error as RngError, RngCore},
    signature::{RandomizedSigner, SignatureEncoding, Verifier},
    traits::PublicKeyParts,
    RsaPrivateKey, RsaPublicKey,
};
use sha2::Sha256;

/// The algorithms of the signer. One today. A second one (another size is no new algorithm; a
/// post-quantum scheme would be) is a new variant with its own two names, and an answer lists one
/// signature per key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    /// RSA PKCS#1 v1.5 with SHA-256.
    RsaSha256,
}

impl Algorithm {
    /// The name in the answer of the signer to the app (`azworkspace_core::domain_connect::SIGNATURE_ALGORITHMS`).
    #[must_use]
    pub const fn wire_id(self) -> &'static str {
        match self {
            Algorithm::RsaSha256 => "rsa-sha256",
        }
    }

    /// The name in the `a=` field of the public key records in DNS.
    #[must_use]
    pub const fn dns_id(self) -> &'static str {
        match self {
            Algorithm::RsaSha256 => "RS256",
        }
    }

    /// The algorithm a DNS record names (`a=RS256`); `None` for one this signer does not know.
    #[must_use]
    pub fn from_dns_id(name: &str) -> Option<Algorithm> {
        match name {
            "RS256" => Some(Algorithm::RsaSha256),
            _ => None,
        }
    }
}

/// The smallest key a provider is asked to verify (and the smallest key this module reads).
pub const MIN_BITS: usize = 2048;
/// The size of a new key unless the operator says another.
pub const DEFAULT_BITS: usize = 3072;
/// The largest key this module makes or reads.
pub const MAX_BITS: usize = 4096;
/// The most characters of a key file this module reads.
const MAX_KEY_TEXT: usize = 16 * 1024;

/// Why a key could not be made, read or used. The text is for the operator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// The size is outside what the signer makes: the three numbers are asked, minimum, maximum.
    Bits { asked: usize, min: usize, max: usize },
    /// The text is not a PKCS#8 private key (PEM, or the base64 of the DER).
    Unreadable,
    /// The text is longer than any key.
    TooLong,
    /// The key has fewer bits than the signer accepts.
    TooSmall { bits: usize },
    /// The key has more bits than the signer accepts.
    TooBig { bits: usize },
    /// The system could not give random bytes.
    NoRandom,
    /// The signing call failed.
    Sign,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Bits { asked, min, max } => write!(f, "a key of {asked} bits is not allowed: the size is from {min} to {max} bits"),
            KeyError::Unreadable => write!(f, "the text is not a PKCS#8 private key (PEM, or the base64 of the DER bytes)"),
            KeyError::TooLong => write!(f, "the key text is longer than any key of {MAX_BITS} bits"),
            KeyError::TooSmall { bits } => write!(f, "the key has {bits} bits: the smallest is {MIN_BITS}"),
            KeyError::TooBig { bits } => write!(f, "the key has {bits} bits: the largest is {MAX_BITS}"),
            KeyError::NoRandom => write!(f, "the system gave no random bytes"),
            KeyError::Sign => write!(f, "the signing call failed"),
        }
    }
}

impl std::error::Error for KeyError {}

/// Random bytes from the system (`getrandom`), for the key and for the blinding.
pub struct SystemRng;

impl RngCore for SystemRng {
    fn next_u32(&mut self) -> u32 {
        let mut bytes = [0_u8; 4];
        self.fill_bytes(&mut bytes);
        u32::from_le_bytes(bytes)
    }

    fn next_u64(&mut self) -> u64 {
        let mut bytes = [0_u8; 8];
        self.fill_bytes(&mut bytes);
        u64::from_le_bytes(bytes)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        // The trait has no error here. A system without random bytes cannot sign safely: stop.
        if self.try_fill_bytes(dest).is_err() {
            panic!("the system gave no random bytes");
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), RngError> {
        getrandom::getrandom(dest).map_err(|e| RngError::from(e.code()))
    }
}

impl CryptoRng for SystemRng {}

/// A private key. The bytes are zeroed when it drops (the RSA crate does that). It never prints.
pub struct PrivateKey {
    inner: RsaPrivateKey,
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrivateKey").field("bits", &(self.inner.size() * 8)).finish_non_exhaustive()
    }
}

fn check_bits(bits: usize) -> Result<(), KeyError> {
    if bits < MIN_BITS {
        Err(KeyError::TooSmall { bits })
    } else if bits > MAX_BITS {
        Err(KeyError::TooBig { bits })
    } else {
        Ok(())
    }
}

impl PrivateKey {
    /// A new key of `bits` bits (`MIN_BITS` to `MAX_BITS`).
    ///
    /// # Errors
    ///
    /// A size outside the range; no random bytes.
    pub fn generate(bits: usize) -> Result<PrivateKey, KeyError> {
        if !(MIN_BITS..=MAX_BITS).contains(&bits) {
            return Err(KeyError::Bits { asked: bits, min: MIN_BITS, max: MAX_BITS });
        }
        Self::generate_any(bits)
    }

    /// A key of any size the RSA crate makes: for the tests, where a 1024-bit key is made in a
    /// moment. Nothing outside this crate reaches it.
    pub(crate) fn generate_any(bits: usize) -> Result<PrivateKey, KeyError> {
        RsaPrivateKey::new(&mut SystemRng, bits).map(|inner| PrivateKey { inner }).map_err(|_| KeyError::NoRandom)
    }

    /// Reads a key: PEM (`-----BEGIN PRIVATE KEY-----`) or the base64 of the PKCS#8 DER bytes,
    /// with or without line breaks.
    ///
    /// # Errors
    ///
    /// The text is not a key; the key is smaller than `MIN_BITS` or larger than `MAX_BITS`.
    pub fn from_text(text: &str) -> Result<PrivateKey, KeyError> {
        if text.len() > MAX_KEY_TEXT {
            return Err(KeyError::TooLong);
        }
        let trimmed = text.trim();
        let inner = if trimmed.starts_with("-----BEGIN") {
            RsaPrivateKey::from_pkcs8_pem(trimmed).map_err(|_| KeyError::Unreadable)?
        } else {
            let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
            let der = base64_decode(&compact).ok_or(KeyError::Unreadable)?;
            RsaPrivateKey::from_pkcs8_der(&der).map_err(|_| KeyError::Unreadable)?
        };
        check_bits(inner.size() * 8)?;
        Ok(PrivateKey { inner })
    }

    /// The key as the base64 of its PKCS#8 DER bytes: no PEM markers, so that a scanner for
    /// secrets in a file or a log does not take a test key for a real one by its look.
    ///
    /// # Errors
    ///
    /// The key could not be written (does not happen for a key this module made or read).
    pub fn to_base64(&self) -> Result<String, KeyError> {
        use base64::Engine as _;
        let document = self.inner.to_pkcs8_der().map_err(|_| KeyError::Unreadable)?;
        Ok(base64::engine::general_purpose::STANDARD.encode(document.as_bytes()))
    }

    /// The public half.
    #[must_use]
    pub fn public(&self) -> PublicKey {
        PublicKey { inner: self.inner.to_public_key() }
    }

    /// The size in bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        self.inner.size() * 8
    }

    /// Signs `message` (RSA PKCS#1 v1.5, SHA-256).
    ///
    /// # Errors
    ///
    /// The RSA call failed.
    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        let signing = SigningKey::<Sha256>::new(self.inner.clone());
        signing.try_sign_with_rng(&mut SystemRng, message).map(|s| s.to_vec()).map_err(|_| KeyError::Sign)
    }
}

/// A public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    inner: RsaPublicKey,
}

impl PublicKey {
    /// Reads a `SubjectPublicKeyInfo` (the bytes of the DER).
    ///
    /// # Errors
    ///
    /// Not a public key; a size outside `MIN_BITS` to `MAX_BITS`.
    pub fn from_spki_der(der: &[u8]) -> Result<PublicKey, KeyError> {
        let inner = RsaPublicKey::from_public_key_der(der).map_err(|_| KeyError::Unreadable)?;
        check_bits(inner.size() * 8)?;
        Ok(PublicKey { inner })
    }

    /// The `SubjectPublicKeyInfo` bytes.
    ///
    /// # Errors
    ///
    /// The key could not be written (does not happen for a key this module made or read).
    pub fn to_spki_der(&self) -> Result<Vec<u8>, KeyError> {
        self.inner.to_public_key_der().map(|d| d.as_bytes().to_vec()).map_err(|_| KeyError::Unreadable)
    }

    /// Whether `signature` is the RS256 signature of `message` under this key.
    #[must_use]
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        let Ok(signature) = Signature::try_from(signature) else { return false };
        VerifyingKey::<Sha256>::new(self.inner.clone()).verify(message, &signature).is_ok()
    }

    /// The size in bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        self.inner.size() * 8
    }
}

/// Standard base64 (with padding) to bytes; `None` for anything else.
#[must_use]
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(text.as_bytes()).ok()
}

/// Bytes to standard base64 (with padding).
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
