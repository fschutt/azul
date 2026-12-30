//! The keys of a space: making one, wrapping it to everybody who has a claim, and opening them (planning/architecture.md
//! sections 5.5 and 5.6).
//!
//! The list of a space names every key by its number and its id (`space_create`, `space_rekey`). The id is made
//! from the whole key, so it fits one key only. **A key counts when the list names it**, whoever has wrapped it.
//!
//! *Example.* Bob is taken out of "plans". Anna's laptop makes key 8 and wraps it to Clara and to the group
//! "sales", whose people open it with the key of the group. It signs `space_rekey` with the number 8 and the id.
//! Bob still knows key 7 and could wrap a key 8 of his own to everybody. No device takes it, because the list
//! names another id.
//!
//! **Older keys.** In a space where whoever comes later may read what is older, key 7 is sealed to key 8. So one
//! wrap opens the whole past. In a space without a past for newcomers there is no such link. The wraps of the
//! older keys stay in both: who made a link could have sealed rubbish in it, and no server can see that.
//!
//! Caller: KEYS-IN and the drive (a space is made, opened and gets its next key), SPACES-APPLY
//! ([`NamedSpaceKey::ctx`], [`ENVELOPE_MOST`]).

use std::collections::BTreeSet;

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;

pub use super::ctx::{KeyWrap, WrapName};
pub use super::ring::{Opened, WrapFailed};
pub use super::space_key::{DedupChoice, SpaceKey};

use super::ring::{open_all, Named};
use super::{unseal, wrap, Ctx, Holds, KeyError, Signer, StrongError, Target};
use crate::ids::{Epoch, KeyId, SpaceId};
use crate::seam::Entropy;

/// The longest envelope with one wrapped key that azlin/1 carries, in bytes. A key of a space makes about
/// 6.6 KB.
///
/// Caller: the test that `azlin-wire` has the same number.
pub const ENVELOPE_MOST: usize = 10 * 1024;

/// A key of a space as the list of the space names it.
///
/// Caller: every function of this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamedSpaceKey {
    /// The space.
    pub space: SpaceId,
    /// The number: 1 for the first key.
    pub epoch: Epoch,
    /// The id of the key ([`SpaceKey::key_id`]).
    pub id: KeyId,
}

impl NamedSpaceKey {
    /// How a new entry of the list names this key.
    pub fn of(key: &SpaceKey) -> NamedSpaceKey {
        NamedSpaceKey { space: *key.space(), epoch: key.epoch, id: key.key_id() }
    }

    /// What an envelope with this key says about itself. A server compares it
    /// ([`StrongEnvelope::check`](super::StrongEnvelope::check)), and so does whoever opens it.
    ///
    /// Caller: this module, SPACES-APPLY.
    pub fn ctx(&self, name: &WrapName) -> Ctx {
        let of = match name {
            WrapName::Key { .. } => Holds::Space(self.space),
            WrapName::Older { .. } => Holds::OlderSpace(self.space),
        };
        Ctx { of, epoch: self.epoch, key: self.id }
    }

    fn is(&self, key: &SpaceKey) -> bool {
        NamedSpaceKey::of(key) == *self
    }
}

/// Makes the first key of a space.
///
/// # Errors
///
/// `Key(Entropy)`.
///
/// Caller: whoever makes a space.
pub fn first_space_key(space: &SpaceId, ent: &mut dyn Entropy) -> Result<SpaceKey, StrongError> {
    SpaceKey::generate(space, Epoch::FIRST, DedupChoice::Fresh, None, ent).map_err(StrongError::Key)
}

/// Makes the key after `newest`, from fresh randomness: whoever has all older keys does not know it.
///
/// `chunks` says whether the key of the pieces of files stays. It does when somebody is taken out, else every
/// file would be uploaded again with its next change. It is a new one when a person asks for that.
///
/// # Errors
///
/// `Key(NotNextEpoch)`: the largest number is used up. `Key(Entropy)`.
///
/// Caller: KEYS-IN.
pub fn next_space_key(newest: &SpaceKey, chunks: DedupChoice, ent: &mut dyn Entropy) -> Result<SpaceKey, StrongError> {
    let epoch = newest.epoch.next().ok_or(StrongError::Key(KeyError::NotNextEpoch))?;
    SpaceKey::generate(newest.space(), epoch, chunks, Some(newest), ent).map_err(StrongError::Key)
}

/// Makes the key after the one that the list names, for somebody who does not have that one and never gets it.
///
/// *Example.* In "Plans" newcomers do not read what is older. Its only manager has left, and Bob, who never was in the space, is
/// named as the new one. Key 7 is not for him, and nobody but him may make key 8. He takes the number from the list and draws the
/// rest, also the key of the pieces of files: each file goes up once more with its next change.
///
/// Such a key has no link to the one before it ([`OlderKey::Unlinked`]). So it is only for a space in which there would be none
/// anyway. In every other one the older files would be closed for whoever comes later, and the caller has to refuse it.
///
/// # Errors
///
/// `Key(NotNextEpoch)`: the largest number is used up. `Key(Entropy)`.
///
/// Caller: KEYS-IN.
pub fn next_key_without_older(newest: &NamedSpaceKey, ent: &mut dyn Entropy) -> Result<SpaceKey, StrongError> {
    let epoch = newest.epoch.next().ok_or(StrongError::Key(KeyError::NotNextEpoch))?;
    SpaceKey::all_fresh(&newest.space, epoch, ent).map_err(StrongError::Key)
}

/// A space as its list has it now, or as it will be with the entry that is just made.
///
/// Caller: [`make_missing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceNow {
    /// The newest key.
    pub newest: NamedSpaceKey,
    /// The keys of everybody who has a claim to it: members, guests, apps and groups. Only good keys: who has a
    /// key that is due gets the key of the space when he has a new one.
    pub receivers: Vec<KemPublic>,
}

/// An older key, for whoever makes the wraps.
///
/// Caller: [`make_missing`].
#[derive(Clone, Copy, Debug)]
pub enum OlderKey<'a> {
    /// There is none: this is the first key.
    First,
    /// Whoever comes later may read what is older, so this key goes along, sealed to the newest one. It is the key
    /// before it. It can be an older one, when the link that was made for it opens nothing.
    Linked(&'a SpaceKey),
    /// Whoever comes later may not read what is older.
    Unlinked,
    /// The newest key is stored already, with or without a link. Only wraps for more people are made.
    Stored,
}

/// Makes every wrap of the newest key that is not in `stored`: the link first, then one for each receiver. It
/// makes all or none: after an error there is no wrap.
///
/// More than 1,000 do not fit into one change. The first 1,000 go with the entry, the others after it.
///
/// # Errors
///
/// `Key(BundleMismatch)`: `key` is not the one that the list names. `Key(NotNextEpoch)`: `older` is not from
/// before it, or says "first" for a later key. `Key(WrongSpace)`: `older` is of another space. `BadReceiver`:
/// a receiver's key is no key, and the error has its id. As [`wrap`].
///
/// Caller: KEYS-IN, the drive.
pub fn make_missing(
    policy: &Policy,
    now: &SpaceNow,
    key: &SpaceKey,
    older: OlderKey<'_>,
    stored: &BTreeSet<WrapName>,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<Vec<KeyWrap>, StrongError> {
    if !now.newest.is(key) {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    let epoch = now.newest.epoch;
    let mut made = Vec::new();
    match (older, epoch.prev()) {
        (OlderKey::First, None) | (OlderKey::Unlinked, Some(_)) | (OlderKey::Stored, _) => {}
        (OlderKey::Linked(older), Some(_)) if older.epoch < epoch => {
            if older.space() != key.space() {
                return Err(StrongError::Key(KeyError::WrongSpace));
            }
            let (to, _) = key.link_key()?;
            let name = WrapName::Older { epoch: older.epoch, to: KeyId::of_kem(&to) };
            if !stored.contains(&name) {
                let ctx = NamedSpaceKey::of(older).ctx(&name);
                let envelope = wrap(policy, &Target { to: &to, ctx: &ctx }, older.to_plaintext().expose(), signer, ent)?;
                made.push(KeyWrap { name, envelope });
            }
        }
        (OlderKey::First | OlderKey::Linked(_), Some(_)) | (OlderKey::Linked(_) | OlderKey::Unlinked, None) => {
            return Err(StrongError::Key(KeyError::NotNextEpoch));
        }
    }
    let plaintext = key.to_plaintext();
    let mut have = stored.clone();
    for to in &now.receivers {
        let name = WrapName::Key { epoch, to: KeyId::of_kem(to) };
        if have.insert(name) {
            let ctx = now.newest.ctx(&name);
            let envelope = wrap(policy, &Target { to, ctx: &ctx }, plaintext.expose(), signer, ent)?;
            made.push(KeyWrap { name, envelope });
        }
    }
    Ok(made)
}

impl Named for NamedSpaceKey {
    type Key = SpaceKey;

    fn epoch(&self) -> Epoch {
        self.epoch
    }

    fn open(&self, policy: &Policy, wrap: &KeyWrap, me: &KemSecret) -> Result<SpaceKey, StrongError> {
        let plaintext = unseal(policy, &wrap.envelope, &self.ctx(&wrap.name), me)?;
        let key = SpaceKey::from_plaintext(&self.space, self.epoch, &plaintext).map_err(StrongError::Key)?;
        if self.is(&key) {
            Ok(key)
        } else {
            Err(StrongError::Key(KeyError::BundleMismatch))
        }
    }

    fn opens_links(key: &SpaceKey) -> Result<KemSecret, StrongError> {
        key.link_key().map(|(_, secret)| secret)
    }
}

/// Opens every key of the space that somebody reaches: the wraps for his own keys and for those of his groups,
/// and through the links the older ones.
///
/// `named` are all keys that the list names, in any order. A wrap of a key that it does not name is left aside.
/// `mine` are the keys that he has, his own older ones and those of his groups too.
///
/// A device that does not have the newest key that the list names writes into the space with no older one: somebody
/// who was taken out would read it.
///
/// # Errors
///
/// `Crypto`: one of `mine` is no key. A wrap that does not open is no error: it stands in [`Opened::failed`].
///
/// Caller: whoever is signed in.
pub fn open_space_keys(policy: &Policy, named: &[NamedSpaceKey], stored: &[KeyWrap], mine: &[&KemSecret]) -> Result<Opened<SpaceKey>, StrongError> {
    open_all(policy, named, stored, mine)
}
