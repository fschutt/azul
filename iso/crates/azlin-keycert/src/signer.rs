//! Who makes a signature: the [`KeySigner`] seam and the in-memory [`MemorySigner`]
//! (planning/architecture.md 1.2 rule 7, 2.5 "a signature covers its domain", 2.19; build unit S45, lane
//! W1-S45a; COMMON-W1R R4).
//!
//! A signature is a [`SignatureSet`]: one signature of each algorithm of the key's suite, a classical and a
//! post-quantum one. Both cover `domain || 0x00 || message`, framed by `azlin_keys::sign::signing_input`, the
//! one place in the engine that writes this rule. A [`Domain`] is a constant of visible ASCII (never a NUL), so
//! no pair of (domain, message) frames to the bytes of another pair, and a signature of one structure is never
//! one of another (`azlin-key-v1` against `azlin-key-revoke-v1`). The signer frames INSIDE `sign`, so a caller
//! never hands it a pre-framed input (double framing is the bug R4 closes).

use std::sync::Mutex;

use azlin_keys::Entropy;
use azlin_regbase::{DocumentKey, Domain, KeyFault, SignatureSet, SignerId, SignerPublic};

/// Why a [`KeySigner`] made no signature.
///
/// Seam: first caller is the [`KeySigner`] implementations of S13e (the key file) and AzCtl (the Keychain), which
/// return it; S13a, S13c and S45d propagate it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The domain is not one a signature may carry ([`Domain::is_wellformed`]).
    #[error("a signature domain is 1 to 64 visible ASCII characters (no space, no NUL)")]
    BadDomain,
    /// The person who holds the key said no (a Touch ID prompt cancelled, a request refused).
    #[error("the holder of the key declined to sign")]
    Declined,
    /// The key store could not sign (a locked Keychain, an unreadable key file, a random source that failed).
    #[error("the key store could not sign")]
    Unavailable,
}

impl From<KeyFault> for SignError {
    fn from(fault: KeyFault) -> SignError {
        match fault {
            KeyFault::BadDomain => SignError::BadDomain,
            KeyFault::Entropy(_) | KeyFault::BadSecret | KeyFault::Refused => {
                SignError::Unavailable
            }
        }
    }
}

/// Whoever holds the private half of a key: AzCtl's Keychain (Touch ID per signature or batch, COMMANDS2
/// 0.4), the payments machine's key file, a test ([`MemorySigner`]).
///
/// `sign` takes the DOMAIN and the MESSAGE and frames them itself, so the holder can show the domain in its
/// prompt and a caller can never pass a framed input (COMMON-W1R R4, C-02). The post-quantum signature takes
/// random bytes: they are the holder's too, so a caller cannot feed a key it does not hold a weak source.
///
/// Seam: implementations belong to the callers (S13e's key file, AzCtl's Keychain); first caller of `sign` is
/// S13c's `Builder::build`, S13a's `sign` and S45d's `sign_row`.
pub trait KeySigner {
    /// The id of the public key this signer signs with.
    fn key_id(&self) -> SignerId;

    /// The signatures of `domain || 0x00 || message`, one of each algorithm. Two calls for one message give
    /// two different sets (the post-quantum signature is randomised), and both verify.
    ///
    /// # Errors
    ///
    /// [`SignError`]: a bad domain, the holder declining, or the key store failing.
    fn sign(&self, domain: &Domain, message: &[u8]) -> Result<SignatureSet, SignError>;
}

/// A [`KeySigner`] whose secret key lives in memory (wiped when dropped): the payments service's signer once it
/// has read its key file, and every test's.
///
/// The key and the random source are the caller's to give: this crate opens neither (a test passes a seeded
/// source, the service the operating system's). A [`DocumentKey`] never reaches a log or a `Debug`.
///
/// Seam: first caller is S13e (azlin-pay-service builds one from its key file) and the tests of S13a, S13c and
/// S45d.
pub struct MemorySigner {
    key: DocumentKey,
    ent: Mutex<Box<dyn Entropy + Send>>,
}

/// Seam: first caller of these functions is S13e (the payments service builds its signer from its key file) and
/// the tests of S13a, S13c and S45d.
impl MemorySigner {
    /// The signer that signs with `key` and draws the random bytes of its signatures from `ent`.
    #[must_use]
    pub fn new(key: DocumentKey, ent: Box<dyn Entropy + Send>) -> MemorySigner {
        MemorySigner {
            key,
            ent: Mutex::new(ent),
        }
    }

    /// The public half: what goes into a [`Statement`](crate::Statement) for this key.
    #[must_use]
    pub fn public_key(&self) -> &SignerPublic {
        self.key.public()
    }
}

impl KeySigner for MemorySigner {
    fn key_id(&self) -> SignerId {
        self.key.public().id()
    }

    fn sign(&self, domain: &Domain, message: &[u8]) -> Result<SignatureSet, SignError> {
        let mut ent = self.ent.lock().map_err(|_| SignError::Unavailable)?;
        Ok(self.key.sign(domain, message, &mut **ent)?)
    }
}

/// The id of the key: neither the secret nor the public key.
impl std::fmt::Debug for MemorySigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemorySigner")
            .field("key_id", &self.key_id())
            .finish_non_exhaustive()
    }
}
