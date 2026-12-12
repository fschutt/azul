//! RS256: RSA PKCS#1 v1.5 over SHA-256. Domain Connect names no other algorithm, so a provider
//! verifies exactly this. The algorithm itself is `azul_crypto::compat::Rs256Key` (suite
//! `compat-domainconnect-rs256`): this module holds no RSA code and names no RSA crate. It adds what
//! the signer needs around it: the text forms of a key (PEM or base64), the errors in the words of
//! the operator, and the public half kept as the bytes of its `SubjectPublicKeyInfo`.
//! Everything outside this module speaks of an [`Algorithm`] (its two names) and of keys.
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

use azul_crypto::{
    compat::{Rs256Key, RS256_DEFAULT_BITS, RS256_MAX_BITS, RS256_MIN_BITS},
    rng::OsRng,
    CryptoError,
};
use zeroize::Zeroizing;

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
pub const MIN_BITS: usize = RS256_MIN_BITS;
/// The size of a new key unless the operator says another.
pub const DEFAULT_BITS: usize = RS256_DEFAULT_BITS;
/// The largest key this module makes or reads.
pub const MAX_BITS: usize = RS256_MAX_BITS;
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

/// The lines around the base64 of a PEM private key.
const PEM_BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
const PEM_END: &str = "-----END PRIVATE KEY-----";

/// The words of the operator for a refusal of `azlin-crypto`.
fn key_error(error: &CryptoError) -> KeyError {
    match error {
        CryptoError::CostOutOfRange { value, .. } => {
            let bits = usize::try_from(*value).unwrap_or(usize::MAX);
            if bits < MIN_BITS {
                KeyError::TooSmall { bits }
            } else {
                KeyError::TooBig { bits }
            }
        }
        CryptoError::TooLarge { .. } => KeyError::TooLong,
        CryptoError::Rng => KeyError::NoRandom,
        _ => KeyError::Unreadable,
    }
}

/// A private key. The bytes are zeroed when it drops (`azlin-crypto` does that). It never prints.
pub struct PrivateKey {
    inner: Rs256Key,
    public: PublicKey,
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrivateKey").field("bits", &self.inner.bits()).finish_non_exhaustive()
    }
}

impl PrivateKey {
    fn from_inner(inner: Rs256Key) -> Result<PrivateKey, KeyError> {
        let spki = inner.public_spki_der().map_err(|e| key_error(&e))?;
        let public = PublicKey { bits: inner.bits(), spki };
        Ok(PrivateKey { inner, public })
    }

    /// A new key of `bits` bits (`MIN_BITS` to `MAX_BITS`).
    ///
    /// # Errors
    ///
    /// A size outside the range; no random bytes.
    pub fn generate(bits: usize) -> Result<PrivateKey, KeyError> {
        if !(MIN_BITS..=MAX_BITS).contains(&bits) {
            return Err(KeyError::Bits { asked: bits, min: MIN_BITS, max: MAX_BITS });
        }
        let inner = Rs256Key::generate(bits, &mut OsRng).map_err(|e| key_error(&e))?;
        Self::from_inner(inner)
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
        let body = match trimmed.strip_prefix(PEM_BEGIN) {
            Some(rest) => rest.strip_suffix(PEM_END).ok_or(KeyError::Unreadable)?,
            None => trimmed,
        };
        let compact: Zeroizing<String> = Zeroizing::new(body.chars().filter(|c| !c.is_whitespace()).collect());
        let der = Zeroizing::new(base64_decode(&compact).ok_or(KeyError::Unreadable)?);
        let inner = Rs256Key::from_pkcs8_der(&der).map_err(|e| key_error(&e))?;
        Self::from_inner(inner)
    }

    /// The key as the base64 of its PKCS#8 DER bytes: no PEM markers, so that a scanner for
    /// secrets in a file or a log does not take a test key for a real one by its look.
    ///
    /// # Errors
    ///
    /// The key could not be written (does not happen for a key this module made or read).
    pub fn to_base64(&self) -> Result<String, KeyError> {
        let der = self.inner.to_pkcs8_der().map_err(|_| KeyError::Unreadable)?;
        Ok(base64_encode(&der))
    }

    /// The public half.
    #[must_use]
    pub fn public(&self) -> PublicKey {
        self.public.clone()
    }

    /// The size in bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        self.inner.bits()
    }

    /// Signs `message` (RSA PKCS#1 v1.5, SHA-256).
    ///
    /// # Errors
    ///
    /// No random bytes for the blinding; the RSA call failed.
    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.inner.sign(message, &mut OsRng).map_err(|e| match e {
            CryptoError::Rng => KeyError::NoRandom,
            _ => KeyError::Sign,
        })
    }
}

/// A public key: the bytes of its `SubjectPublicKeyInfo`, read and size-checked.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicKey {
    spki: Vec<u8>,
    bits: usize,
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublicKey").field("bits", &self.bits).finish_non_exhaustive()
    }
}

impl PublicKey {
    /// Reads a `SubjectPublicKeyInfo` (the bytes of the DER).
    ///
    /// # Errors
    ///
    /// Not a public key; a size outside `MIN_BITS` to `MAX_BITS`.
    pub fn from_spki_der(der: &[u8]) -> Result<PublicKey, KeyError> {
        let bits = Rs256Key::public_bits(der).map_err(|e| key_error(&e))?;
        Ok(PublicKey { spki: der.to_vec(), bits })
    }

    /// The `SubjectPublicKeyInfo` bytes.
    ///
    /// # Errors
    ///
    /// Never today: the bytes were read when the key was made. The result stays so that a key
    /// kept in another form can fail here.
    #[allow(clippy::unnecessary_wraps)]
    pub fn to_spki_der(&self) -> Result<Vec<u8>, KeyError> {
        Ok(self.spki.clone())
    }

    /// Whether `signature` is the RS256 signature of `message` under this key.
    #[must_use]
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        Rs256Key::verify(&self.spki, message, signature)
    }

    /// The size in bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        self.bits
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
