//! One key of a space, and what is made from it (planning/architecture.md section 5.5 "Space key, per epoch").
//!
//! It has two seeds. *Example.* Bob is taken out of "plans", and the space gets key 8. The first seed is new: with it are
//! sealed the list of the files and the marks of what was written last, and Bob does not know it. The second one names and
//! seals the pieces of the files, and it goes over from key 7: with a new one, every file would be uploaded whole with its
//! next change. When a person asks for that, both seeds are new.
//!
//! A key can be moved and read, and it cannot be copied by accident:
//!
//! ```compile_fail
//! fn needs_clone<T: Clone>() {}
//! needs_clone::<azlin_keys::strong::space::SpaceKey>();
//! ```

use core::fmt;

use azul_crypto::kdf::Blake3Derive;
use azul_crypto::kem::{KemPublic, KemSecret};
use zeroize::Zeroizing;

use super::{kem_of, KeyError, StrongError};
use crate::derive::{derive, derive_public, CHAIN_WRAP, K_CHUNK, K_SEAL, SPACE_KEY_ID};
use crate::ids::{Epoch, KeyId, SpaceId};
use crate::seam::Entropy;
use crate::secret::Secret;

/// Whether the seed of the pieces of files goes over to the next key.
///
/// Caller: [`next_space_key`](super::space::next_space_key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DedupChoice {
    /// It stays: somebody was taken out.
    Carry,
    /// A new one is drawn: a person asked for new keys of everything.
    Fresh,
}

/// The seed of the pieces of files, and the number of the key for which it was drawn.
struct DedupSeed {
    epoch: Epoch,
    seed: Secret<32>,
}

/// One key of a space. The seeds are wiped when dropped and never printed. A second owner is made only by
/// [`SpaceKey::duplicate`].
///
/// Caller: [`space`](super::space), whoever is signed in.
pub struct SpaceKey {
    /// Its number, from 1. Read it; never change it.
    pub epoch: Epoch,
    space: SpaceId,
    seal: Secret<32>,
    dedup: DedupSeed,
}

impl SpaceKey {
    /// The length of the bytes that a wrap of a key carries.
    pub const LEN: usize = 68;

    /// Makes the key with the number `epoch`: 32 bytes for the first seed and, unless the second one goes over from
    /// `prev`, 32 bytes for that. The first seed comes from the source alone, so whoever has all older keys does not
    /// know it. A wrong order is refused before anything is drawn.
    ///
    /// # Errors
    ///
    /// `MissingPrevious`, `WrongSpace`, `NotNextEpoch`: only key 1 has none before it, and each other one follows a key
    /// of the same space with the number before it. `Entropy`: the source failed, and there is no key.
    pub fn generate(space: &SpaceId, epoch: Epoch, dedup: DedupChoice, prev: Option<&SpaceKey>, ent: &mut dyn Entropy) -> Result<SpaceKey, KeyError> {
        match prev {
            None if epoch == Epoch::FIRST => {}
            None => return Err(KeyError::MissingPrevious),
            Some(prev) if prev.space != *space => return Err(KeyError::WrongSpace),
            Some(prev) if prev.epoch.next() == Some(epoch) => {}
            Some(_) => return Err(KeyError::NotNextEpoch),
        }
        let carried = match (dedup, prev) {
            (DedupChoice::Carry, Some(prev)) => Some(prev.dedup.duplicate()),
            (DedupChoice::Carry, None) => return Err(KeyError::MissingPrevious),
            (DedupChoice::Fresh, _) => None,
        };
        let seal = Secret::generate(ent)?;
        let dedup = match carried {
            Some(seed) => seed,
            None => DedupSeed { epoch, seed: Secret::generate(ent)? },
        };
        Ok(SpaceKey { epoch, space: *space, seal, dedup })
    }

    /// Makes the key with the number `epoch` without the one before it: both seeds are new. See
    /// [`next_key_without_older`](super::space::next_key_without_older), the only caller.
    pub(super) fn all_fresh(space: &SpaceId, epoch: Epoch, ent: &mut dyn Entropy) -> Result<SpaceKey, KeyError> {
        let seal = Secret::generate(ent)?;
        let dedup = DedupSeed { epoch, seed: Secret::generate(ent)? };
        Ok(SpaceKey { epoch, space: *space, seal, dedup })
    }

    /// Reads [`SpaceKey::to_plaintext`] as the key `epoch` of `space`.
    ///
    /// # Errors
    ///
    /// `BadPlaintext`: there are not exactly 68 bytes, or the number inside is 0 or later than `epoch`.
    pub fn from_plaintext(space: &SpaceId, epoch: Epoch, bytes: &[u8]) -> Result<SpaceKey, KeyError> {
        let (seal, rest) = bytes.split_first_chunk::<32>().ok_or(KeyError::BadPlaintext)?;
        let (seed, rest) = rest.split_first_chunk::<32>().ok_or(KeyError::BadPlaintext)?;
        let drawn_for = <[u8; 4]>::try_from(rest).map_err(|_| KeyError::BadPlaintext)?;
        let drawn_for = Epoch::new(u32::from_be_bytes(drawn_for)).ok_or(KeyError::BadPlaintext)?;
        if drawn_for > epoch {
            return Err(KeyError::BadPlaintext);
        }
        let dedup = DedupSeed { epoch: drawn_for, seed: Secret::from_bytes(*seed) };
        Ok(SpaceKey { epoch, space: *space, seal: Secret::from_bytes(*seal), dedup })
    }

    /// The 68 bytes that a wrap of this key carries: the first seed, the second one, and the number of the key for which
    /// the second one was drawn (four bytes, the highest first).
    pub fn to_plaintext(&self) -> Secret<{ SpaceKey::LEN }> {
        let mut out = Secret::from_bytes([0u8; SpaceKey::LEN]);
        let drawn_for = self.dedup.epoch.get().to_be_bytes();
        let bytes = self.seal.expose().iter().chain(self.dedup.seed.expose()).chain(&drawn_for);
        for (slot, byte) in out.expose_mut().iter_mut().zip(bytes) {
            *slot = *byte;
        }
        out
    }

    /// The key that seals the lists, the marks and the logs of the space. Every key of a space has another one.
    pub fn k_seal(&self) -> Secret<32> {
        derive(&K_SEAL, &self.seal)
    }

    /// The key that names and seals the pieces of files. It stays the same until a person asks for new keys of everything.
    pub fn k_chunk(&self) -> Secret<32> {
        derive(&K_CHUNK, &self.dedup.seed)
    }

    /// The id by which the list of the space names this key. It is made from the space, the number and both seeds, so it
    /// fits one key only, and it says nothing of the seeds.
    pub fn key_id(&self) -> KeyId {
        let mut whole = Zeroizing::new(Vec::with_capacity(16 + 4 + SpaceKey::LEN));
        whole.extend_from_slice(self.space.as_bytes());
        whole.extend_from_slice(&self.epoch.get().to_be_bytes());
        whole.extend_from_slice(self.to_plaintext().expose());
        KeyId::from_bytes(derive_public(&SPACE_KEY_ID, &whole))
    }

    /// The space.
    pub fn space(&self) -> &SpaceId {
        &self.space
    }

    /// The number of the key for which the seed of the pieces was drawn. A piece says it, so that whoever reads it knows
    /// which key opens it.
    pub fn dedup_epoch(&self) -> Epoch {
        self.dedup.epoch
    }

    /// The key pair to which an older key of the space is sealed: the link. It is made from the first seed, under a context
    /// of its own. So whoever has only [`SpaceKey::k_seal`] or [`SpaceKey::k_chunk`] opens no older key.
    pub(super) fn link_key(&self) -> Result<(KemPublic, KemSecret), StrongError> {
        let mut stream = Blake3Derive::new(CHAIN_WRAP.as_str());
        stream.update(self.seal.expose());
        let mut seeds = Zeroizing::new([0u8; 96]);
        stream.finish_into(seeds.as_mut_slice());
        kem_of(&[seeds.as_slice()])
    }

    /// A second owner of the same key. Every copy of a key in a program is a call of this function.
    pub fn duplicate(&self) -> SpaceKey {
        SpaceKey { epoch: self.epoch, space: self.space, seal: self.seal.duplicate(), dedup: self.dedup.duplicate() }
    }
}

impl DedupSeed {
    fn duplicate(&self) -> DedupSeed {
        DedupSeed { epoch: self.epoch, seed: self.seed.duplicate() }
    }
}

/// Prints the space and the numbers, and no byte of the key.
impl fmt::Debug for SpaceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpaceKey({}, {}, pieces from {}, ***)", self.space, self.epoch, self.dedup.epoch)
    }
}
