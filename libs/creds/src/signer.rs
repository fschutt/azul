//! The seam of the key holder (planning/architecture.md section 2.19: "Plaintext only in memory ... On
//! disk only sealed"; section 2.4: "The voters hold the identity key and the credential key, both
//! sealed to each voter through the Raft log"; section 1.4 rule 1: I/O is a parameter).
//!
//! A [`Signer`] is a key that can sign: a voter's memory, the payments machine, AzCtl's Keychain behind
//! a Touch ID prompt. The production holders are NOT here (S9f's `KeyHolder` and S9-int hold the keys in
//! locked memory; AzCtl's `KeySigner` is S45a's): this crate takes a `&dyn Signer` and never sees a
//! seed.
//!
//! A signer takes a typed [`SignOrder`] and never loose bytes: what the signature is for, whom it is
//! about, which number it has, and the canonical bytes of that one document. It answers with a signature
//! set (a classical and a post-quantum signature, both needed) over the order's
//! [`SignOrder::preimage`]. The random bytes a signature takes come in as a parameter.
//!
//! [`SeedSigner`] holds its key in memory, for the tests and for the hosts that really hold it there (a
//! voter's credential key). It never prints it, and wipes it on drop.

use core::fmt;

use azlin_keys::Entropy;
use azlin_regbase::{document_verifier, DocumentKey, KeyFault, SignatureSet, SignerPublic};

use crate::order::SignOrder;

/// Why a key's holder gave no signature. The holder is a person at a prompt, a locked keychain or a
/// machine that may be down: its refusal is its own answer and never a default.
///
/// Caller: `Signer::sign`; the issuers and `certify` pass it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The holder refused: a prompt was declined, or the key may not sign this.
    #[error("the key's holder refused to sign")]
    Refused,
    /// The holder cannot be reached or the key is not loaded.
    #[error("the key's holder is unavailable")]
    Unavailable,
    /// The key could not make a signature: the random source failed, or the crypto library refused.
    #[error("the key made no signature: {0}")]
    Key(#[from] KeyFault),
}

/// A key that can sign documents: its public half, and a signature set for a typed order.
///
/// Implements planning/architecture.md section 2.4 and section 2.19 (who holds the keys).
///
/// Seam: S9f (`KeyHolder` opens the sealed keys of a voter and wraps them in a `SeedSigner`), S45a
/// (`KeySigner` for AzCtl's payments and operator keys), S13a (signs entitlements through
/// `sign_entitlement` at N24), NODEKEYS (a program of its own that holds the keys); `certify`,
/// `sign_entitlement` and the issuers call it.
pub trait Signer {
    /// The public key of this signer.
    fn public(&self) -> SignerPublic;

    /// The signature set over the order's [`SignOrder::preimage`], or why the holder gave none. A holder
    /// may look at [`SignOrder::what`] and refuse.
    fn sign(&self, order: &SignOrder, ent: &mut dyn Entropy) -> Result<SignatureSet, SignError>;
}

/// A signer that holds its key in memory: the seeds of all algorithms of the suite, wiped on drop, never
/// printed.
///
/// Seam: S9f (a voter's credential key in locked memory) and every test of the crate and of the lanes
/// that build on it.
pub struct SeedSigner {
    key: DocumentKey,
}

impl SeedSigner {
    /// The signer that holds this key.
    ///
    /// Caller: S9f (a key that was opened from its sealed copy).
    pub fn new(key: DocumentKey) -> SeedSigner {
        SeedSigner { key }
    }

    /// The signer of these secret bytes ([`DocumentKey::secret`]). The caller's bytes stay the caller's.
    ///
    /// # Errors
    ///
    /// [`KeyFault::BadSecret`] for bytes that are no secret key of a document signer.
    pub fn from_secret(secret: &[u8]) -> Result<SeedSigner, KeyFault> {
        DocumentKey::from_secret(secret).map(SeedSigner::new)
    }

    /// A signer with a fresh key: the seeds come from the entropy seam; on a failure there is no key.
    ///
    /// # Errors
    ///
    /// [`KeyFault::Entropy`] when the random source fails.
    ///
    /// Caller: S9f's rotation (the leader makes the next credential key).
    pub fn generate(ent: &mut dyn Entropy) -> Result<SeedSigner, KeyFault> {
        DocumentKey::generate(ent).map(SeedSigner::new)
    }
}

impl Signer for SeedSigner {
    fn public(&self) -> SignerPublic {
        self.key.public().clone()
    }

    fn sign(&self, order: &SignOrder, ent: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
        Ok(self.key.sign(order.domain(), order.payload(), ent)?)
    }
}

/// Prints `SeedSigner(<redacted>)`: not the seeds, not the public key.
impl fmt::Debug for SeedSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SeedSigner(<redacted>)")
    }
}

/// Why a checked signature was not made (crate-internal: each caller maps it to its own error).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignFailure {
    /// The holder gave no signature.
    Sign(SignError),
    /// The holder's signature does not verify under its own public key.
    Fault,
}

/// A signature set for `order` that has been CHECKED against the signer's own public key: a holder that
/// returns a signature which does not verify (a failing module, a key that is not the one it names) is
/// caught here and never signs anything that leaves (planning/architecture.md section 1.4 rule 11:
/// invariants are asserted in production; one verification at issue time).
pub(crate) fn sign_checked(
    signer: &dyn Signer,
    order: &SignOrder,
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, SignFailure> {
    let sig = signer.sign(order, ent).map_err(SignFailure::Sign)?;
    if !azlin_seams::mutant!("creds_signer_unchecked") {
        signer
            .public()
            .check(&document_verifier(), &order.preimage(), &sig)
            .map_err(|_| SignFailure::Fault)?;
    }
    Ok(sig)
}
