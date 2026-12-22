//! ES256 (ECDSA over NIST P-256 with SHA-256) for the protocols that fix it. A WebAuthn
//! authenticator signs with a hardware P-256 key, and an OpenID Connect provider may sign an ID
//! token with it (RFC 7518, section 3.4). A certificate authority fixes it too: the account key of an
//! ACME client (RFC 8555) and the signature of a certificate request are ES256 or RSA, and the suite
//! `compat-acme-es256` names that use. Our own signatures use the signature sets of [`crate::sig`],
//! never this.
//!
//! [`es256_verify`] and [`es256_verify_der`] verify. [`Es256Key`] makes a key pair from the caller's
//! random source (or reads one from its 32-byte secret) and signs. The nonce of a signature is
//! DETERMINISTIC (RFC 6979, with SHA-256), not hedged: the same key and message give the same signature,
//! and no random source is read when signing.
//!
//! The entry in the structure of the crate is `compat-acme-es256` (0x8006), named "protocol-forced
//! classical (RFC 8555)": the only keys of this build that are ES256 are the ones an ACME client makes for a
//! certificate authority, which fixes ES256 or RS256. This step is classical and outside the post-quantum
//! default of the suites. The suite has no key exchange and no signature set, so no suite of the default
//! (3) or of the roots (4) reaches it, nothing seals or signs with it, and no default is made from it. A
//! caller that makes a key passes the random source of the operating system (`OsRng`, feature `os-rng`); this
//! crate does no I/O and takes whatever [`Rng`] it is given.
//!
//! A key and a signature are read strictly. A public key is the 65 bytes of an uncompressed SEC1
//! point that lies on the curve. A signature is the 64 bytes `r || s` of a JWS, or its DER form of
//! a WebAuthn assertion, with both numbers in range. Anything else gives `false`.
//!
//! Backend: `p256` 0.14 (RustCrypto).

use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};

use zeroize::Zeroize;

use crate::error::CryptoError;
use crate::rng::Rng;
use crate::secret::Secret;

/// The length of a public key: `0x04 || x || y`.
pub const ES256_PUBLIC_LEN: usize = 65;
/// The length of a signature as a JWS carries it: `r || s`.
pub const ES256_SIGNATURE_LEN: usize = 64;
/// The longest DER signature: two integers of 33 bytes with their headers, and the sequence header.
pub const ES256_DER_SIGNATURE_MAX_LEN: usize = 72;
/// The length of the secret of a key: the 32-byte scalar.
pub const ES256_SECRET_LEN: usize = 32;
/// How many random scalars a key generation tries before it gives up. A scalar is out of range with a
/// chance of about 2^-32, so the second try is already a rarity.
const KEYGEN_TRIES: usize = 8;

/// The key of an uncompressed SEC1 point, or `None` when the bytes are not one that lies on the
/// curve. A compressed point is refused, so that one key has one form.
fn key_of(public_sec1: &[u8]) -> Option<VerifyingKey> {
    if public_sec1.len() != ES256_PUBLIC_LEN || public_sec1.first() != Some(&0x04) {
        return None;
    }
    VerifyingKey::from_sec1_bytes(public_sec1).ok()
}

/// Whether `public_sec1` is a public key of this scheme: the 65 bytes of an uncompressed point that lies
/// on the curve. A caller that keeps a key asks before it keeps it.
#[must_use]
pub fn es256_public_check(public_sec1: &[u8]) -> bool {
    key_of(public_sec1).is_some()
}

/// Whether `signature` (`r || s`, 64 bytes) is a signature of `message` under the public key
/// `public_sec1`. Every malformed input gives `false`.
#[must_use]
pub fn es256_verify(public_sec1: &[u8], message: &[u8], signature: &[u8]) -> bool {
    if signature.len() != ES256_SIGNATURE_LEN {
        return false;
    }
    let (Some(key), Ok(signature)) = (key_of(public_sec1), Signature::from_slice(signature)) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

/// Whether `signature_der` (the DER sequence of two integers, at most 72 bytes) is a signature of
/// `message` under the public key `public_sec1`. Every malformed input gives `false`.
#[must_use]
pub fn es256_verify_der(public_sec1: &[u8], message: &[u8], signature_der: &[u8]) -> bool {
    if signature_der.len() > ES256_DER_SIGNATURE_MAX_LEN {
        return false;
    }
    let (Some(key), Ok(signature)) = (key_of(public_sec1), Signature::from_der(signature_der)) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

/// An ES256 key pair.
pub struct Es256Key {
    key: SigningKey,
    public: [u8; ES256_PUBLIC_LEN],
}

impl core::fmt::Debug for Es256Key {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Es256Key(..)")
    }
}

impl Es256Key {
    /// A new key from the random source of the caller.
    ///
    /// # Errors
    ///
    /// [`CryptoError::Rng`] when the source fails or gives eight scalars in a row that are out of range.
    pub fn generate(rng: &mut dyn Rng) -> Result<Es256Key, CryptoError> {
        for _ in 0..KEYGEN_TRIES {
            let mut bytes = zeroize::Zeroizing::new([0u8; ES256_SECRET_LEN]);
            rng.fill(&mut bytes[..]).map_err(|_| CryptoError::Rng)?;
            if let Ok(key) = Es256Key::from_secret(&bytes[..]) {
                return Ok(key);
            }
        }
        Err(CryptoError::Rng)
    }

    /// The key of a secret scalar of 32 bytes, as [`Es256Key::secret`] gives it.
    ///
    /// # Errors
    ///
    /// [`CryptoError::BadKey`] for a secret that is not 32 bytes or is zero or not below the order of the curve.
    pub fn from_secret(secret: &[u8]) -> Result<Es256Key, CryptoError> {
        if secret.len() != ES256_SECRET_LEN {
            return Err(CryptoError::BadKey("es256-secret-length"));
        }
        let key = SigningKey::from_slice(secret).map_err(|_| CryptoError::BadKey("es256-secret"))?;
        let point = key.verifying_key().to_sec1_point(false);
        let public: [u8; ES256_PUBLIC_LEN] = point.as_bytes().try_into().map_err(|_| CryptoError::BadKey("es256-public"))?;
        Ok(Es256Key { key, public })
    }

    /// The secret scalar, for the file or the key store that keeps it. The [`Secret`] is wiped when dropped, and so is the
    /// temporary copy that this function reads it through. What it cannot promise: the array that is moved into the [`Secret`] may
    /// leave a copy in the stack frame of this call until something overwrites it (Rust does not wipe a moved value).
    #[must_use]
    pub fn secret(&self) -> Secret<ES256_SECRET_LEN> {
        let mut bytes = self.key.to_bytes();
        let mut out = [0u8; ES256_SECRET_LEN];
        out.copy_from_slice(bytes.as_slice());
        bytes.as_mut_slice().zeroize();
        Secret::new(out)
    }

    /// The public key: `0x04 || x || y`.
    #[must_use]
    pub fn public_sec1(&self) -> &[u8; ES256_PUBLIC_LEN] {
        &self.public
    }

    /// The signature of `message` as a JWS carries it: `r || s`, 64 bytes. The same key and message give the same signature.
    ///
    /// # Errors
    ///
    /// [`CryptoError::Malformed`] when the signing fails, which a valid key does not do.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; ES256_SIGNATURE_LEN], CryptoError> {
        let signature: Signature = self.key.try_sign(message).map_err(|_| CryptoError::Malformed("es256-sign"))?;
        let bytes = signature.to_bytes();
        let mut out = [0u8; ES256_SIGNATURE_LEN];
        if bytes.as_slice().len() != ES256_SIGNATURE_LEN {
            return Err(CryptoError::Malformed("es256-signature-length"));
        }
        out.copy_from_slice(bytes.as_slice());
        Ok(out)
    }
}

/// One integer of a signature as DER: leading zeros dropped, one zero put in front when the high bit is set.
fn der_integer(number: &[u8]) -> Vec<u8> {
    let mut digits: Vec<u8> = number.iter().copied().skip_while(|byte| *byte == 0).collect();
    if digits.first().is_none_or(|byte| byte & 0x80 != 0) {
        digits.insert(0, 0);
    }
    let mut out = vec![0x02, digits.len() as u8];
    out.extend(digits);
    out
}

/// The DER form of a signature of 64 bytes (`r || s`): the sequence of two integers that a certificate request and a
/// certificate carry (`ecdsa-with-SHA256`). `None` when `signature` is not 64 bytes.
#[must_use]
pub fn es256_signature_to_der(signature: &[u8]) -> Option<Vec<u8>> {
    if signature.len() != ES256_SIGNATURE_LEN {
        return None;
    }
    let mut body = der_integer(&signature[..32]);
    body.extend(der_integer(&signature[32..]));
    let mut out = vec![0x30, body.len() as u8];
    out.extend(body);
    Some(out)
}

#[cfg(test)]
#[path = "es256_test.rs"]
mod es256_test;
