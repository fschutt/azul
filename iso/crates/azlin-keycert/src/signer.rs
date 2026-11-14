//! What a signature covers, and who makes one: [`signing_input`], the [`KeySigner`] seam and the in-memory
//! [`MemorySigner`] (planning/architecture.md 1.2 rule 7, 2.5 "a signature covers its domain", 2.19; build
//! unit S45, lane W1-S45a; COMMON-W1R R4).
//!
//! The ONE signing rule of wave 1: a signature is made over `domain || 0x00 || message`. A domain is a
//! constant string of visible ASCII (never a NUL), so no pair of (domain, message) frames to the bytes of
//! another pair, and a signature of one structure is never one of another (`azlin-key-v1` against
//! `azlin-key-revoke-v1`). The signer frames INSIDE `sign`, so a caller never hands it a pre-framed input
//! (double framing is the bug R4 closes).
//!
//! R4 says the framing lives once in `azlin_keys::sign::signing_input`; this crate's manifest (final, written
//! by the scaffold) has no `azlin-keys`, so [`signing_input`] is the same few lines here, pinned to the
//! bytes by hand in the tests (drift row X-DELTA-W1S45A-6). The integration unit makes this one call the
//! other.

use azlin_proto::Secret;
use ed25519_dalek::{Signer as _, SigningKey};

use crate::ids::{KeyId, PublicKey, Signature};

/// The most characters of a signature domain.
///
/// Caller: [`signing_input`] in this crate.
pub const MAX_DOMAIN: usize = 64;

/// A signature domain is 1 to [`MAX_DOMAIN`] visible ASCII characters (no space, no NUL, no control
/// character): the NUL that ends it in a signed input must not be able to appear inside it.
///
/// Seam: the error of [`signing_input`]; first caller is S42-INT's `MapKeys` implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a signature domain is 1 to 64 visible ASCII characters (no space, no NUL)")]
pub struct BadDomain;

pub(crate) fn check_domain(domain: &str) -> Result<(), BadDomain> {
    let visible = domain.bytes().all(|b| (0x21..=0x7e).contains(&b));
    if domain.is_empty() || domain.len() > MAX_DOMAIN || !visible {
        return Err(BadDomain);
    }
    Ok(())
}

/// The bytes an Ed25519 signature covers: `domain`, one `0x00`, `message`.
///
/// # Errors
///
/// [`BadDomain`] for a domain that could be confused with part of the message.
///
/// Seam: first caller is S42-INT, whose [`MapKeys`](crate::MapKeys) implementation over
/// `azlin_proto::placement::sign` checks a map key's signature over exactly these bytes.
pub fn signing_input(domain: &str, message: &[u8]) -> Result<Vec<u8>, BadDomain> {
    check_domain(domain)?;
    let mut input = Vec::with_capacity(domain.len() + 1 + message.len());
    input.extend_from_slice(domain.as_bytes());
    input.push(0);
    input.extend_from_slice(message);
    Ok(input)
}

/// Why a [`KeySigner`] made no signature.
///
/// Seam: first caller is the [`KeySigner`] implementations of S13e (the key file) and AzCtl (the Keychain), which
/// return it; S13a, S13c and S45d propagate it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The domain is not one a signature may carry ([`BadDomain`]).
    #[error("a signature domain is 1 to 64 visible ASCII characters (no space, no NUL)")]
    BadDomain,
    /// The person who holds the key said no (a Touch ID prompt cancelled, a request refused).
    #[error("the holder of the key declined to sign")]
    Declined,
    /// The key store could not sign (a locked Keychain, an unreadable key file).
    #[error("the key store could not sign")]
    Unavailable,
}

impl From<BadDomain> for SignError {
    fn from(_: BadDomain) -> SignError {
        SignError::BadDomain
    }
}

/// Whoever holds the private half of a key: AzCtl's Keychain (Touch ID per signature or batch, COMMANDS2
/// 0.4), the payments machine's key file, a test ([`MemorySigner`]).
///
/// `sign` takes the DOMAIN and the MESSAGE and frames them itself ([`signing_input`]), so the holder can show
/// the domain in its prompt and a caller can never pass a framed input (COMMON-W1R R4, C-02).
///
/// Seam: implementations belong to the callers (S13e's key file, AzCtl's Keychain); first caller of `sign` is
/// S13c's `Builder::build`, S13a's `sign` and S45d's `sign_row`.
pub trait KeySigner {
    /// The id of the public key this signer signs with.
    fn key_id(&self) -> KeyId;

    /// The signature of `domain || 0x00 || message`.
    ///
    /// # Errors
    ///
    /// [`SignError`]: a bad domain, the holder declining, or the key store failing.
    fn sign(&self, domain: &str, message: &[u8]) -> Result<Signature, SignError>;
}

/// A [`KeySigner`] whose 32-byte seed lives in memory (wiped when dropped): the payments service's signer
/// once it has read its key file, and every test's.
///
/// The seed is the caller's to make: this crate draws no randomness (a test passes a seeded one, the service
/// the operating system's). A seed is a [`Secret`], so it never reaches a log or a `Debug`.
///
/// Seam: first caller is S13e (azlin-pay-service builds one from its key file) and the tests of S13a, S13c and
/// S45d.
pub struct MemorySigner {
    seed: Secret<[u8; 32]>,
    public: PublicKey,
}

/// Seam: first caller of these functions is S13e (the payments service builds its signer from its key file) and
/// the tests of S13a, S13c and S45d.
impl MemorySigner {
    /// The signer of the Ed25519 key whose seed is `seed`.
    #[must_use]
    pub fn from_seed(seed: Secret<[u8; 32]>) -> MemorySigner {
        let public = PublicKey::from_bytes(
            SigningKey::from_bytes(seed.expose())
                .verifying_key()
                .to_bytes(),
        );
        MemorySigner { seed, public }
    }

    /// The public half: what goes into a [`Statement`](crate::Statement) for this key.
    #[must_use]
    pub fn public_key(&self) -> PublicKey {
        self.public
    }
}

impl KeySigner for MemorySigner {
    fn key_id(&self) -> KeyId {
        self.public.id()
    }

    fn sign(&self, domain: &str, message: &[u8]) -> Result<Signature, SignError> {
        let input = signing_input(domain, message)?;
        // the key lives only for this call: it wipes itself when it drops
        let key = SigningKey::from_bytes(self.seed.expose());
        let signature = key.try_sign(&input).map_err(|_| SignError::Unavailable)?;
        Ok(Signature::from_bytes(signature.to_bytes()))
    }
}

impl std::fmt::Debug for MemorySigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemorySigner")
            .field("key_id", &self.public.id())
            .finish_non_exhaustive()
    }
}
