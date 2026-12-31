//! The signed bytes of an entry.
//!
//! An entry is a text and a signature set over it. The device seals the whole with the key of the space and stores it, and then it moves
//! the head to it.

use azlin_regbase::{signing_input, DocumentKey, Domain, KeyFault, SignerId};
use azlin_seams::{hash48, Entropy, Hash48};

use crate::body::{Body, Flaw};
use crate::codec;
use crate::names::{EntryName, EntryRef, LogPoint, Replaced};

/// The signature domain of an entry. Nothing else is signed under it, so a signature of another document never fits an entry.
pub const ENTRY_V2: Domain = Domain::new("azlin-space-entry-v2");

/// The hash domain of an entry.
const ENTRY_HASH_DOMAIN: &str = "azlin-space-entry-hash-v1";

/// The hash of an entry: SHA-384 over its opened bytes, the signatures included. So an entry whose signature was exchanged for another good
/// one of the same device is another entry.
#[must_use]
pub fn hash_of(opened: &[u8]) -> Hash48 {
    hash48(ENTRY_HASH_DOMAIN, &[opened])
}

/// What the signatures of an entry cover.
pub(crate) fn signed_input(text: &[u8]) -> Vec<u8> {
    signing_input(&ENTRY_V2, text)
}

/// Why no entry was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MakeError {
    /// The entry does not hold together.
    #[error("this is no entry: {0}")]
    Flaw(#[from] Flaw),
    /// It names more than an entry can hold.
    #[error("the entry is too long")]
    TooLong,
    /// The author names another key than the one that signs.
    #[error("the author of the entry names another key than the one that signs")]
    OtherKey {
        /// The key that the author names.
        named: SignerId,
        /// The key that was given to sign with.
        given: SignerId,
    },
    /// The key gave no signature.
    #[error("the entry was not signed: {0}")]
    Key(#[from] KeyFault),
}

/// A signed entry, before it is sealed and stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    bytes: Vec<u8>,
    point: LogPoint,
    replaced: Replaced,
}

impl Written {
    /// The bytes to seal.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The number and the hash. A device that writes these down before it sends the entry can find out later whether it arrived, also when
    /// the answer of the server got lost: [`crate::Walk::has`].
    #[must_use]
    pub const fn point(&self) -> LogPoint {
        self.point
    }

    /// The entry under the name of its object. This is what the head points to.
    #[must_use]
    pub const fn at(&self, name: EntryName) -> EntryRef {
        EntryRef {
            point: self.point,
            name,
            replaced: self.replaced,
        }
    }
}

impl Body {
    /// Signs it with the key of the device that makes the entry.
    ///
    /// # Errors
    ///
    /// [`MakeError`]. Nothing is signed that a reader of this crate could not read.
    pub fn sign(&self, key: &DocumentKey, ent: &mut dyn Entropy) -> Result<Written, MakeError> {
        self.sound()?;
        let given = key.public().id();
        if self.author.signer != given {
            return Err(MakeError::OtherKey {
                named: self.author.signer,
                given,
            });
        }
        self.sign_as_it_is(key, ent)
    }

    /// Signs whatever stands here, also an entry that no device would make. The tests need such entries, to see that they are refused.
    pub(crate) fn sign_as_it_is(
        &self,
        key: &DocumentKey,
        ent: &mut dyn Entropy,
    ) -> Result<Written, MakeError> {
        let text = codec::write_text(self).ok_or(MakeError::TooLong)?;
        let signatures = key.sign(&ENTRY_V2, &text, ent)?;
        let bytes = codec::write_entry(&text, &signatures).ok_or(MakeError::TooLong)?;
        let point = LogPoint {
            number: self.number,
            hash: hash_of(&bytes),
        };
        Ok(Written {
            bytes,
            point,
            replaced: self.before.replaced(),
        })
    }
}
