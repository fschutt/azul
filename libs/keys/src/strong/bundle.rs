//! The seeds of one person or one device, and why a key was refused (planning/architecture.md section 5.5 "Keys").
//!
//! A person has one bundle in each account, sealed to every device of hers. A device has one of its own. The two are
//! separate draws, never made from each other: *Example.* Anna's phone is in two accounts. If the key of a person were
//! made from the key of the phone, a server could see that both accounts belong to one person.
//!
//! The seeds make the strong keys ([`StrongKeys::from_bundle`](super::StrongKeys::from_bundle)): the first one signs, the
//! other two open. So a wrap with a bundle inside has 128 bytes to carry, and a person has one thing to keep.
//!
//! A bundle can be moved, and it cannot be copied by accident:
//!
//! ```compile_fail
//! fn needs_clone<T: Clone>() {}
//! needs_clone::<azlin_keys::strong::KeyBundle>();
//! ```

use core::fmt;

use crate::error::EntropyError;
use crate::seam::Entropy;
use crate::secret::Secret;
use crate::sign::SignKeypair;

/// Why a key was not made, or is not the right one. It has no data that could carry a key.
///
/// Caller: this module, [`person`](super::person), [`space`](super::space).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyError {
    /// The entropy seam failed: no key was made.
    Entropy(EntropyError),
    /// The bytes are no key: a wrong length, or a number inside that cannot be.
    BadPlaintext,
    /// It is another key than the one that the signed log or list names.
    BundleMismatch,
    /// The key belongs to another space.
    WrongSpace,
    /// A new key has the number after the one before it, and this one has not.
    NotNextEpoch,
    /// The key before it is needed and was not given.
    MissingPrevious,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Entropy(e) => write!(f, "no key: {e}"),
            KeyError::BadPlaintext => f.write_str("the bytes are no key of this kind"),
            KeyError::BundleMismatch => f.write_str("it is another key than the one that is named"),
            KeyError::WrongSpace => f.write_str("the key belongs to another space"),
            KeyError::NotNextEpoch => f.write_str("the number is not the one after the key before it"),
            KeyError::MissingPrevious => f.write_str("the key before it is needed and missing"),
        }
    }
}

impl std::error::Error for KeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            KeyError::Entropy(e) => Some(e),
            KeyError::BadPlaintext | KeyError::BundleMismatch | KeyError::WrongSpace | KeyError::NotNextEpoch | KeyError::MissingPrevious => None,
        }
    }
}

impl From<EntropyError> for KeyError {
    fn from(e: EntropyError) -> KeyError {
        KeyError::Entropy(e)
    }
}

/// The seeds of one person or one device. Wiped when dropped, never printed. A second owner is made only by
/// [`KeyBundle::duplicate`].
///
/// Caller: whoever opens an account, is let in or gets a new key, and the store of a device.
pub struct KeyBundle {
    /// The seed of the Ed25519 key. The seed of the ML-DSA-87 key comes from it.
    sign: Secret<32>,
    /// The two seeds from which the key that opens is made.
    kem: (Secret<32>, Secret<64>),
}

impl KeyBundle {
    /// The length of the bytes that a wrap of a bundle carries.
    pub const LEN: usize = 128;

    /// Draws new seeds: 32 bytes, 32 bytes and 64 bytes, in this order.
    ///
    /// # Errors
    ///
    /// `Entropy`: the source failed, and there is no bundle.
    pub fn generate(ent: &mut dyn Entropy) -> Result<KeyBundle, KeyError> {
        let sign = Secret::generate(ent)?;
        let first = Secret::generate(ent)?;
        let second = Secret::generate(ent)?;
        Ok(KeyBundle { sign, kem: (first, second) })
    }

    /// Reads [`KeyBundle::to_plaintext`].
    ///
    /// # Errors
    ///
    /// `BadPlaintext`: there are not exactly 128 bytes.
    pub fn from_plaintext(bytes: &[u8]) -> Result<KeyBundle, KeyError> {
        let (sign, rest) = bytes.split_first_chunk::<32>().ok_or(KeyError::BadPlaintext)?;
        let (first, rest) = rest.split_first_chunk::<32>().ok_or(KeyError::BadPlaintext)?;
        let second = Secret::from_slice(rest).ok_or(KeyError::BadPlaintext)?;
        Ok(KeyBundle { sign: Secret::from_bytes(*sign), kem: (Secret::from_bytes(*first), second) })
    }

    /// The 128 bytes that a wrap of this bundle carries: the seeds in the order in which they were drawn.
    pub fn to_plaintext(&self) -> Secret<{ KeyBundle::LEN }> {
        let mut out = Secret::from_bytes([0u8; KeyBundle::LEN]);
        let bytes = self.sign.expose().iter().chain(self.kem.0.expose()).chain(self.kem.1.expose());
        for (slot, byte) in out.expose_mut().iter_mut().zip(bytes) {
            *slot = *byte;
        }
        out
    }

    /// The Ed25519 key: one half of what signs. [`StrongKeys::from_bundle`](super::StrongKeys::from_bundle) adds the other.
    pub fn signer(&self) -> SignKeypair {
        SignKeypair::from_seed(&self.sign)
    }

    /// The seeds of the key that opens.
    pub(super) fn kem_seeds(&self) -> [&[u8]; 2] {
        [self.kem.0.expose(), self.kem.1.expose()]
    }

    /// A second owner of the same seeds. Every copy of a bundle in a program is a call of this function.
    pub fn duplicate(&self) -> KeyBundle {
        KeyBundle { sign: self.sign.duplicate(), kem: (self.kem.0.duplicate(), self.kem.1.duplicate()) }
    }
}

/// Prints `KeyBundle(***)`.
impl fmt::Debug for KeyBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyBundle(***)")
    }
}
