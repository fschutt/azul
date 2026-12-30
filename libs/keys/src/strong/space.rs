//! The keys of a space: making one, wrapping it to everybody who has a claim, opening it, and which old
//! wraps may go (planning/architecture.md sections 5.5 and 5.6).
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
//! wrap opens the whole past, and the others of key 7 may go. In a space without a past for newcomers there is no
//! such link, and the wraps of the older keys stay.
//!
//! **Whose own key is due** gets no wrap. He is [`StillToCome::Somebody`], and until he has his, no older wrap
//! goes: it is all that he can open.
//!
//! Caller: KEYS-IN and the drive (a space is made, opened and gets its next key), SPACES-APPLY (`ENVELOPE_MOST`).

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::seal;

pub use crate::space::{DedupChoice, SpaceKey};

use super::person::WrapName;
use super::{chain_wrap, kem_of, wrap, Signer, StrongEnvelope, StrongError, Target};
use crate::envelope::Ctx;
use crate::ids::{DeviceId, Epoch, KeyId, SpaceId};
use crate::member::KeyError;
use crate::seam::Entropy;

/// The longest envelope with one wrapped key that azlin/1 carries, in bytes.
///
/// Caller: the test that `azlin-wire` has the same number.
pub const ENVELOPE_MOST: usize = 8 * 1024;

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

/// Whether somebody has a claim to the key and cannot get it yet.
///
/// Caller: [`SpaceNow`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StillToCome {
    /// Everybody who has a claim is among the receivers.
    Nobody,
    /// Somebody's own key is due, or he has none yet. He gets the key of the space when he has his.
    Somebody,
}

/// A space as its list has it now, or as it will be with the entry that is just made.
///
/// Caller: [`make_missing`], [`may_go`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceNow {
    /// The newest key.
    pub newest: NamedSpaceKey,
    /// The keys of everybody who has a claim to it: members, guests, apps and groups. Only good keys, never one
    /// that is due.
    pub receivers: Vec<KemPublic>,
    /// Whether this is everybody.
    pub still_to_come: StillToCome,
}

/// The key before the newest one, for whoever makes the wraps.
///
/// Caller: [`make_missing`].
#[derive(Clone, Copy, Debug)]
pub enum OlderKey<'a> {
    /// There is none: this is the first key.
    First,
    /// Whoever comes later may read what is older, so this key goes along, sealed to the new one.
    Linked(&'a SpaceKey),
    /// Whoever comes later may not read what is older.
    Unlinked,
    /// The newest key is stored already, with or without a link. Only wraps for more people are made.
    Stored,
}

/// A wrapped key of a space with its name.
///
/// Caller: what [`make_missing`] gives, for `SpaceChange.keys` and `keys_add`; what [`SpaceRing::open`] reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceWrap {
    /// Its name.
    pub name: WrapName,
    /// The id of the key that it is sealed to: `recipient` in azlin/1. For a link this is a key that comes from
    /// the next key of the space, and nobody has published it.
    pub to: KeyId,
    /// The envelope.
    pub envelope: StrongEnvelope,
}

/// Makes every wrap of the newest key that is not in `stored`: the link first, then one for each receiver. It
/// makes all or none: after an error there is no wrap.
///
/// More than 1,000 do not fit into one change. The first 1,000 go with the entry, the others after it.
///
/// # Errors
///
/// `Key(BundleMismatch)`: `key` is not the one that the list names. `Key(NotNextEpoch)`: `older` is not the key
/// before it, or says "first" for a later key. As [`wrap`].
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
) -> Result<Vec<SpaceWrap>, StrongError> {
    if !now.newest.is(key) {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    let (space, epoch) = (now.newest.space, now.newest.epoch);
    let mut made = Vec::new();
    match (older, epoch.prev()) {
        (OlderKey::First, None) | (OlderKey::Unlinked, Some(_)) | (OlderKey::Stored, _) => {}
        (OlderKey::Linked(older), Some(before)) => {
            let name = WrapName::Older { epoch: before };
            if !stored.contains(&name) {
                let (public, _) = kem_of(&key.chain_secret())?;
                let envelope = chain_wrap(policy, older, key, &space, signer, ent)?;
                made.push(SpaceWrap { name, to: KeyId::of_kem(&public), envelope });
            }
        }
        (OlderKey::First, Some(_)) | (OlderKey::Linked(_) | OlderKey::Unlinked, None) => {
            return Err(StrongError::Key(KeyError::NotNextEpoch));
        }
    }
    let ctx = Ctx::space_epoch(&space, epoch);
    let plaintext = key.to_plaintext();
    let mut have = stored.clone();
    for public in &now.receivers {
        let to = KeyId::of_kem(public);
        let name = WrapName::Key { epoch, to };
        if have.insert(name) {
            let envelope = wrap(policy, &Target { to: public, ctx: &ctx }, plaintext.expose(), signer, ent)?;
            made.push(SpaceWrap { name, to, envelope });
        }
    }
    Ok(made)
}

/// Opens a wrap of the key `named`.
///
/// **The signature is not asked here.** The id in the list fits one key only, so the right key is right whoever
/// has wrapped it, also when his device was taken out since. With a wrong key inside, the signature says whose
/// device made it.
///
/// # Errors
///
/// `CtxMismatch`: it is for another space or another number. `Crypto`: `me` does not open it, or a byte was
/// changed. `Key(BundleMismatch)`: another key is inside than the one that the list names.
///
/// Caller: [`SpaceRing::open`], the drive.
pub fn open_space_key(policy: &Policy, envelope: &StrongEnvelope, named: &NamedSpaceKey, me: &KemSecret) -> Result<SpaceKey, StrongError> {
    open_for(policy, envelope, &Ctx::space_epoch(&named.space, named.epoch), named, me)
}

/// Opens a link: the key `named` with the key after it.
///
/// # Errors
///
/// As [`open_space_key`], and `Key(NotNextEpoch)` when `newer` is not the key after it.
///
/// Caller: [`SpaceRing::open`].
pub fn open_older_space_key(policy: &Policy, link: &StrongEnvelope, named: &NamedSpaceKey, newer: &SpaceKey) -> Result<SpaceKey, StrongError> {
    if *newer.space() != named.space || named.epoch.next() != Some(newer.epoch) {
        return Err(StrongError::Key(KeyError::NotNextEpoch));
    }
    let (_, secret) = kem_of(&newer.chain_secret())?;
    open_for(policy, link, &Ctx::chain(&named.space, named.epoch), named, &secret)
}

fn open_for(policy: &Policy, envelope: &StrongEnvelope, ctx: &Ctx, named: &NamedSpaceKey, me: &KemSecret) -> Result<SpaceKey, StrongError> {
    if envelope.ctx != *ctx {
        return Err(StrongError::CtxMismatch);
    }
    let plaintext = seal::open(policy, me, ctx.as_str().as_bytes(), &envelope.sealed)?;
    let key = SpaceKey::from_plaintext(&named.space, named.epoch, &plaintext).map_err(StrongError::Key)?;
    if named.is(&key) {
        Ok(key)
    } else {
        Err(StrongError::Key(KeyError::BundleMismatch))
    }
}

/// The keys of one space that a device has opened. Every one of them is named by the list.
///
/// Caller: KEYS-IN, the drive.
#[derive(Debug)]
pub struct SpaceRing {
    newest: NamedSpaceKey,
    keys: BTreeMap<Epoch, SpaceKey>,
}

/// A wrap that is for a key of this device and does not open.
///
/// Caller: [`OpenedSpace`]; the window that says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrapFailed {
    /// Its name.
    pub name: WrapName,
    /// The device that made it, as the envelope says. The server has checked its signature.
    pub made_by: DeviceId,
    /// Why it does not open.
    pub why: StrongError,
}

/// What [`SpaceRing::open`] gives.
///
/// Caller: KEYS-IN, the drive.
#[derive(Debug)]
pub struct OpenedSpace {
    /// The keys.
    pub ring: SpaceRing,
    /// The wraps that did not open. One of them does not stop the others.
    pub failed: Vec<WrapFailed>,
}

/// The key that something new is written with.
///
/// Caller: [`SpaceRing::to_write`].
#[derive(Debug)]
pub enum ToWrite<'a> {
    /// This one: the newest that the list names.
    With(&'a SpaceKey),
    /// The space has a newer key, and this device does not have it. It writes with no older one, because somebody
    /// who was taken out would read it.
    Missing {
        /// The key that is missing.
        newest: NamedSpaceKey,
        /// The number of the newest one that this device has.
        has: Option<Epoch>,
    },
}

impl SpaceRing {
    /// Opens everything that somebody reaches: the wraps for his own keys and for those of his groups, and with
    /// them the links to the older keys.
    ///
    /// `newest` is the last key that the list names, `older` all before it, in any order. A wrap of a key that
    /// neither names is left aside. `mine` are the keys that he has, his own older ones and those of his groups
    /// too.
    ///
    /// # Errors
    ///
    /// `Crypto`: one of `mine` is no key.
    ///
    /// Caller: KEYS-IN, the drive.
    pub fn open(
        policy: &Policy,
        newest: &NamedSpaceKey,
        older: &[NamedSpaceKey],
        stored: &[SpaceWrap],
        mine: &[&KemSecret],
    ) -> Result<OpenedSpace, StrongError> {
        let named: BTreeMap<Epoch, &NamedSpaceKey> = older.iter().chain([newest]).map(|key| (key.epoch, key)).collect();
        let mut keys: BTreeMap<Epoch, SpaceKey> = BTreeMap::new();
        let mut failed = Vec::new();
        let mut take = |keys: &mut BTreeMap<Epoch, SpaceKey>, wrap: &SpaceWrap, opened: Result<SpaceKey, StrongError>| match opened {
            Ok(key) => {
                keys.insert(key.epoch, key);
            }
            Err(why) => failed.push(WrapFailed { name: wrap.name, made_by: *wrap.envelope.signer(), why }),
        };
        for me in mine {
            let id = KeyId::of_kem(&me.public()?);
            for wrap in stored.iter().filter(|wrap| wrap.to == id) {
                match (wrap.name, named.get(&wrap.name.epoch())) {
                    (WrapName::Key { epoch, .. }, Some(key)) if !keys.contains_key(&epoch) => {
                        take(&mut keys, wrap, open_space_key(policy, &wrap.envelope, key, me));
                    }
                    (WrapName::Key { .. } | WrapName::Older { .. }, _) => {}
                }
            }
        }
        // From the newest key down: a link opens with the key after it.
        for (epoch, key) in named.iter().rev() {
            if keys.contains_key(epoch) {
                continue;
            }
            for wrap in stored.iter().filter(|wrap| wrap.name == WrapName::Older { epoch: *epoch }) {
                let newer = epoch.next().and_then(|next| keys.get(&next));
                let Some(newer) = newer else { break };
                let opened = open_older_space_key(policy, &wrap.envelope, key, newer);
                take(&mut keys, wrap, opened);
                if keys.contains_key(epoch) {
                    break;
                }
            }
        }
        Ok(OpenedSpace { ring: SpaceRing { newest: *newest, keys }, failed })
    }

    /// A ring with a key that this device has just made.
    ///
    /// Caller: whoever makes a space or its next key, after the entry counts.
    pub fn with(mut self, key: SpaceKey) -> SpaceRing {
        self.newest = NamedSpaceKey::of(&key);
        self.keys.insert(key.epoch, key);
        self
    }

    /// The ring of a new space.
    ///
    /// Caller: whoever makes a space, after the entry counts.
    pub fn of_first(key: SpaceKey) -> SpaceRing {
        SpaceRing { newest: NamedSpaceKey::of(&key), keys: BTreeMap::from([(key.epoch, key)]) }
    }

    /// The key with this number, to read something old.
    pub fn get(&self, epoch: Epoch) -> Option<&SpaceKey> {
        self.keys.get(&epoch)
    }

    /// The numbers of the keys, the oldest first.
    pub fn held(&self) -> impl Iterator<Item = Epoch> + '_ {
        self.keys.keys().copied()
    }

    /// The key to write with: the newest one, or none at all.
    ///
    /// Caller: everything that writes into a space.
    pub fn to_write(&self) -> ToWrite<'_> {
        match self.keys.get(&self.newest.epoch) {
            Some(key) => ToWrite::With(key),
            None => ToWrite::Missing { newest: self.newest, has: self.keys.keys().next_back().copied() },
        }
    }
}

/// Which stored wraps may be deleted, now that the entry of the newest key counts and its wraps are stored.
///
/// While somebody who has a claim does not have the newest key, none. Then these:
///
/// * the newest key for somebody who is no receiver, for example the key that a member had before;
/// * an older key, if the links from it to the newest one are all there.
///
/// The links stay, and so does a key with a higher number than the list has: its entry may be on its way. In a
/// space without links the older keys stay with those who have them. Who was taken out is not among the people
/// whom the server gives anything.
///
/// Caller: SPACES-APPLY.
pub fn may_go(now: &SpaceNow, stored: &BTreeSet<WrapName>) -> Vec<WrapName> {
    let newest = now.newest.epoch;
    let receivers: BTreeSet<KeyId> = now.receivers.iter().map(KeyId::of_kem).collect();
    let mut all = receivers.iter().map(|to| WrapName::Key { epoch: newest, to: *to });
    let complete = match now.still_to_come {
        StillToCome::Nobody => !receivers.is_empty() && all.all(|name| stored.contains(&name)),
        StillToCome::Somebody => false,
    };
    if !complete {
        return Vec::new();
    }
    // The oldest key that the newest one opens through the links.
    let mut reached = newest;
    while let Some(before) = reached.prev() {
        if !stored.contains(&WrapName::Older { epoch: before }) {
            break;
        }
        reached = before;
    }
    let goes = |name: &WrapName| match name {
        WrapName::Older { .. } => false,
        WrapName::Key { epoch, to } if *epoch == newest => !receivers.contains(to),
        WrapName::Key { epoch, .. } => *epoch < newest && *epoch >= reached,
    };
    stored.iter().copied().filter(goes).collect()
}
