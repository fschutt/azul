//! RS256 (RSASSA-PKCS1-v1_5 with SHA-256) for the protocols that fix it. Domain Connect signs the
//! apply link with it (suite `compat-domainconnect-rs256`). Our own signatures use the signature
//! sets of [`crate::sig`], never this.
//!
//! Backend: `rsa` 0.10 (RustCrypto, constant-time big integers). Every signature is blinded with
//! bytes from the caller's source (RUSTSEC-2023-0071 is the reason). Key sizes run from 2048 to 4096
//! bits; a key outside that range is refused with the numbers.

use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use rsa::sha2::Sha256;
use rsa::traits::PublicKeyParts;
use rsa::{PrivateKey, PublicKey};
use rand_core::{TryCryptoRng, TryRng};
use zeroize::Zeroizing;

use crate::error::{CryptoError, RngError};
use crate::rng::Rng;

/// The smallest modulus accepted, in bits.
pub const RS256_MIN_BITS: usize = 2048;
/// The largest modulus accepted, in bits.
pub const RS256_MAX_BITS: usize = 4096;
/// The modulus of a new key when the caller has no other wish.
pub const RS256_DEFAULT_BITS: usize = 3072;
/// The longest PKCS#8 private key read: a 4096-bit key is about 2.4 KB, the rest is slack.
pub const RS256_MAX_PKCS8_LEN: usize = 8 * 1024;
/// The longest SubjectPublicKeyInfo read: a 4096-bit key is about 550 bytes.
pub const RS256_MAX_SPKI_LEN: usize = 1024;

/// The caller's [`Rng`] as the random source of `rsa`. A failing source fails the operation.
struct Source<'a>(&'a mut dyn Rng);

impl TryRng for Source<'_> {
    type Error = RngError;

    fn try_next_u32(&mut self) -> Result<u32, RngError> {
        let mut bytes = [0u8; 4];
        self.0.fill(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, RngError> {
        let mut bytes = [0u8; 8];
        self.0.fill(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(dst)
    }
}

impl TryCryptoRng for Source<'_> {}

fn bits_in_range(bits: usize) -> Result<(), CryptoError> {
    if (RS256_MIN_BITS..=RS256_MAX_BITS).contains(&bits) {
        Ok(())
    } else {
        Err(CryptoError::CostOutOfRange {
            what: "rsa-bits",
            value: bits as u64,
            min: RS256_MIN_BITS as u64,
            max: RS256_MAX_BITS as u64,
        })
    }
}

fn bits_of(key: &impl PublicKeyParts) -> usize {
    key.n().bit_width() as usize
}

fn map_error(error: &rsa::Error) -> CryptoError {
    match error {
        rsa::Error::Rng => CryptoError::Rng,
        _ => CryptoError::BadKey("rsa-key"),
    }
}

/// An RSA private key for RS256. Wiped when dropped, never printed.
pub struct Rs256Key {
    key: PrivateKey,
}

impl Rs256Key {
    /// A new key of `bits` (2048 to 4096; [`RS256_DEFAULT_BITS`] is the usual choice) from the
    /// caller's random source. Public exponent 65537.
    ///
    /// # Errors
    ///
    /// `CostOutOfRange` for a size outside the range, `Rng` when the source fails.
    pub fn generate(bits: usize, rng: &mut dyn Rng) -> Result<Rs256Key, CryptoError> {
        bits_in_range(bits)?;
        let key = PrivateKey::new(&mut Source(rng), bits).map_err(|e| map_error(&e))?;
        Ok(Rs256Key { key })
    }

    /// The key of a PKCS#8 `PrivateKeyInfo` (DER).
    ///
    /// # Errors
    ///
    /// `TooLarge` above [`RS256_MAX_PKCS8_LEN`], `BadKey` for a key that is not RSA or does not
    /// check, `CostOutOfRange` for a size outside the range.
    pub fn from_pkcs8_der(der: &[u8]) -> Result<Rs256Key, CryptoError> {
        if der.len() > RS256_MAX_PKCS8_LEN {
            return Err(CryptoError::TooLarge { what: "rsa-pkcs8", len: der.len(), max: RS256_MAX_PKCS8_LEN });
        }
        let key = PrivateKey::from_pkcs8_der(der).map_err(|_| CryptoError::BadKey("rsa-pkcs8"))?;
        bits_in_range(bits_of(&key))?;
        key.validate().map_err(|_| CryptoError::BadKey("rsa-key"))?;
        Ok(Rs256Key { key })
    }

    /// The key as PKCS#8 `PrivateKeyInfo` (DER). Store it only sealed.
    ///
    /// # Errors
    ///
    /// `BadKey` if the encoder refuses the key (it does not for a key made here).
    pub fn to_pkcs8_der(&self) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let document = self.key.to_pkcs8_der().map_err(|_| CryptoError::BadKey("rsa-pkcs8"))?;
        Ok(Zeroizing::new(document.as_bytes().to_vec()))
    }

    /// The size of the modulus in bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        bits_of(&self.key)
    }

    /// The public key as `SubjectPublicKeyInfo` (DER): the `p=` value of a Domain Connect record
    /// is its Base64.
    ///
    /// # Errors
    ///
    /// `BadKey` if the encoder refuses the key (it does not for a key made here).
    pub fn public_spki_der(&self) -> Result<Vec<u8>, CryptoError> {
        let document = self.key.as_public_key().to_public_key_der().map_err(|_| CryptoError::BadKey("rsa-spki"))?;
        Ok(document.as_bytes().to_vec())
    }

    /// RS256 over `message`, blinded with bytes drawn from `rng`. The signature has the length of
    /// the modulus in bytes.
    ///
    /// # Errors
    ///
    /// `Rng` when the source fails.
    pub fn sign(&self, message: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
        self.key.pkcs1v15_sign_with_rng::<Sha256, _>(&mut Source(rng), message).map_err(|e| map_error(&e))
    }

    /// The size in bits of the RSA key of a `SubjectPublicKeyInfo` (DER), when it is one this module
    /// takes: what a reader of key records (DNS) asks before it trusts a key.
    ///
    /// # Errors
    ///
    /// `TooLarge` above [`RS256_MAX_SPKI_LEN`], `BadKey` for bytes that are not an RSA public key
    /// (also a key under 1024 bits, which the backend does not parse), `CostOutOfRange` with the
    /// size for a key outside 2048 to 4096 bits.
    pub fn public_bits(public_spki_der: &[u8]) -> Result<usize, CryptoError> {
        parse_public(public_spki_der).map(|key| bits_of(&key))
    }

    /// Whether `signature` is RS256 of `message` under the key of `public_spki_der`. Anything that
    /// does not parse, a key outside 2048 to 4096 bits, a signature of the wrong length and a wrong
    /// signature all give `false`. [`Rs256Key::public_bits`] tells which of the first two it was.
    #[must_use]
    pub fn verify(public_spki_der: &[u8], message: &[u8], signature: &[u8]) -> bool {
        parse_public(public_spki_der).is_ok_and(|key| key.pkcs1v15_verify::<Sha256>(message, signature).is_ok())
    }
}

/// The public key of a `SubjectPublicKeyInfo`, its size checked.
fn parse_public(der: &[u8]) -> Result<PublicKey, CryptoError> {
    if der.len() > RS256_MAX_SPKI_LEN {
        return Err(CryptoError::TooLarge { what: "rsa-spki", len: der.len(), max: RS256_MAX_SPKI_LEN });
    }
    let key = PublicKey::from_public_key_der(der).map_err(|_| CryptoError::BadKey("rsa-spki"))?;
    bits_in_range(bits_of(&key))?;
    Ok(key)
}

impl core::fmt::Debug for Rs256Key {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Rs256Key(..)")
    }
}

// Every test draws from the operating system's source (`OsRng`), which a build without `os-rng` does not have.
#[cfg(all(test, feature = "os-rng"))]
#[path = "rs256_test.rs"]
mod rs256_test;
