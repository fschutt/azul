//! The public state of the keys, and the secrets that one person has opened from it.
//!
//! [`KeyTree`] is public data from two places. **Which key a group has comes from the team log**, from the
//! signed entries `group_rekey`. The wraps come from the server. A wrap of a key that the log does not name is
//! refused, so a server cannot give a group a key of its own.
//!
//! [`KeyRing`] is what one person has opened: the secrets of the group keys that she reaches. It is never
//! stored here and never sent.

use core::fmt;
use std::collections::BTreeMap;

use azlin_keys::strong::StrongError;
use azlin_keys::{DeviceId, Epoch, GroupId, KeyId};
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::Policy;

use crate::error::TreeError;
use crate::limits::{cap, TreeLimits};
use crate::wrap::{open_wrap, Slot, Wrap};

/// A key of a group as the team log names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRecord {
    /// The group.
    pub group: GroupId,
    /// The number of the key: 1 for the first one, one more for each `group_rekey`.
    pub epoch: Epoch,
    /// The public half.
    pub public: KemPublic,
}

/// The keys that the log names and the wraps of the server, for all groups of one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyTree {
    pub(crate) named: BTreeMap<(GroupId, Epoch), KeyRecord>,
    pub(crate) wraps: BTreeMap<Slot, Wrap>,
}

/// Why a stored wrap is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyRefused {
    /// The log names no key of this group with this number.
    NotNamed,
    /// The envelope says that another key is inside than the one that the log names, or it is for another receiver.
    OtherPlace,
    /// There is one at this place already.
    Twice,
}

/// A stored wrap that is not taken. It counts as missing, so the next run makes a good one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused {
    /// Its place.
    pub slot: Slot,
    /// Why.
    pub why: WhyRefused,
}

/// What [`KeyTree::read`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadTree {
    /// The tree.
    pub tree: KeyTree,
    /// The wraps that are not in it.
    pub refused: Vec<Refused>,
}

impl KeyTree {
    /// A tree without keys.
    #[must_use]
    pub fn new() -> KeyTree {
        KeyTree::default()
    }

    /// The tree of all keys that the log names, old ones too, and of the wraps that the server has. One bad
    /// wrap does not make the others unreadable.
    ///
    /// # Errors
    ///
    /// `NamedTwice`; `TooMany` over the caps.
    pub fn read(
        named: Vec<KeyRecord>,
        stored: Vec<Wrap>,
        limits: &TreeLimits,
    ) -> Result<ReadTree, TreeError> {
        cap("keys", named.len(), limits.max_keys)?;
        cap("wraps", stored.len(), limits.max_wraps)?;
        let mut tree = KeyTree::new();
        for key in named {
            let group = key.group;
            if tree.named.insert((group, key.epoch), key).is_some() {
                return Err(TreeError::NamedTwice(group));
            }
        }
        let mut refused = Vec::new();
        for wrap in stored {
            let slot = wrap.slot();
            let why = match tree.named.get(&(wrap.group, wrap.epoch)) {
                None => WhyRefused::NotNamed,
                Some(named) if !wrap.fits_its_place(named) => WhyRefused::OtherPlace,
                Some(_) if tree.wraps.contains_key(&slot) => WhyRefused::Twice,
                Some(_) => {
                    tree.wraps.insert(slot, wrap);
                    continue;
                }
            };
            refused.push(Refused { slot, why });
        }
        Ok(ReadTree { tree, refused })
    }

    /// The newest key of a group. To an older one nobody seals anything.
    #[must_use]
    pub fn current(&self, group: &GroupId) -> Option<&KeyRecord> {
        self.keys_of(*group).next_back()
    }

    /// The key of a group with this number.
    #[must_use]
    pub fn key(&self, group: &GroupId, epoch: Epoch) -> Option<&KeyRecord> {
        self.named.get(&(*group, epoch))
    }

    /// The keys of one group, the oldest first.
    pub fn keys_of(&self, group: GroupId) -> impl DoubleEndedIterator<Item = &KeyRecord> {
        let all = (group, Epoch::FIRST)..=(group, LAST);
        self.named.range(all).map(|(_, key)| key)
    }

    /// All keys, in the order of the groups and the numbers.
    pub fn keys(&self) -> impl Iterator<Item = &KeyRecord> {
        self.named.values()
    }

    /// All wraps, in the order of their places.
    pub fn wraps(&self) -> impl Iterator<Item = &Wrap> {
        self.wraps.values()
    }

    /// How many wraps there are.
    #[must_use]
    pub fn wrap_count(&self) -> usize {
        self.wraps.len()
    }

    /// The wraps of one key of a group.
    pub fn wraps_at(&self, group: GroupId, epoch: Epoch) -> impl Iterator<Item = &Wrap> {
        let first = (group, epoch, KeyId::from_bytes([0; KeyId::LEN]));
        let last = (group, epoch, KeyId::from_bytes([255; KeyId::LEN]));
        self.wraps.range(first..=last).map(|(_, wrap)| wrap)
    }
}

/// The largest number that a key can have.
const LAST: Epoch = match Epoch::new(u32::MAX) {
    Some(last) => last,
    None => Epoch::FIRST,
};

/// The secrets that one person has opened.
#[derive(Default)]
pub struct KeyRing {
    keys: BTreeMap<(GroupId, Epoch), KemSecret>,
}

impl fmt::Debug for KeyRing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyRing({} keys, ..)", self.keys.len())
    }
}

impl KeyRing {
    /// An empty ring.
    #[must_use]
    pub fn new() -> KeyRing {
        KeyRing::default()
    }

    /// The secret of a key of a group.
    #[must_use]
    pub fn get(&self, group: &GroupId, epoch: Epoch) -> Option<&KemSecret> {
        self.keys.get(&(*group, epoch))
    }

    /// Whether the ring holds this key.
    #[must_use]
    pub fn has(&self, group: &GroupId, epoch: Epoch) -> bool {
        self.keys.contains_key(&(*group, epoch))
    }

    pub(crate) fn insert(&mut self, group: GroupId, epoch: Epoch, key: KemSecret) {
        self.keys.insert((group, epoch), key);
    }

    /// How many keys the ring holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the ring is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The secrets. Whoever opens the key of a space tries each of them, because the space can be shared with
    /// any of the groups.
    pub fn secrets(&self) -> impl Iterator<Item = &KemSecret> {
        self.keys.values()
    }

    /// The group and the number of every key in the ring, in order.
    pub fn held(&self) -> impl Iterator<Item = (GroupId, Epoch)> + '_ {
        self.keys.keys().copied()
    }
}

/// A wrap that is for somebody's key and does not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    /// The place of the wrap.
    pub slot: Slot,
    /// The device that made it, as the envelope says.
    pub made_by: DeviceId,
    /// Why it does not open.
    pub why: StrongError,
}

/// What [`unlock`] opened.
#[derive(Debug)]
pub struct Unlocked {
    /// The keys that the person reaches.
    pub ring: KeyRing,
    /// The wraps on her way that did not open. One that fails does not stop the others.
    pub failed: Vec<Failed>,
}

/// Opens everything that one person reaches: first the wraps for her own keys, then, again and again, the
/// wraps for the keys that came out. So a member of a group reaches the groups above it.
///
/// `mine` are all her keys, the newest and the older ones. *Reason:* her key changed yesterday, and nobody has
/// wrapped the key of "sales" to the new one yet.
///
/// Whether she has the newest key of a group says [`KeyTree::current`] together with [`KeyRing::has`]. A
/// server that hides the newest wrap can only make it missing, never make an older key the newest one.
///
/// # Errors
///
/// `Keys`: one of `mine` is no key.
pub fn unlock(tree: &KeyTree, mine: &[&KemSecret], policy: &Policy) -> Result<Unlocked, TreeError> {
    let mut by_receiver: BTreeMap<KeyId, Vec<&Wrap>> = BTreeMap::new();
    for wrap in tree.wraps() {
        by_receiver.entry(wrap.to).or_default().push(wrap);
    }
    let mut ring = KeyRing::new();
    let mut failed = Vec::new();
    let mut open_with = |id: &KeyId, secret: &KemSecret, ring: &KeyRing| {
        let mut opened: BTreeMap<(GroupId, Epoch), KemSecret> = BTreeMap::new();
        for wrap in by_receiver.get(id).into_iter().flatten() {
            let place = (wrap.group, wrap.epoch);
            let Some(named) = tree.named.get(&place) else {
                continue;
            };
            if ring.has(&wrap.group, wrap.epoch) || opened.contains_key(&place) {
                continue;
            }
            match open_wrap(policy, wrap, &named.public, secret) {
                Ok(key) => {
                    opened.insert(place, key);
                }
                Err(why) => failed.push(Failed {
                    slot: wrap.slot(),
                    made_by: *wrap.envelope.signer(),
                    why,
                }),
            }
        }
        opened
    };
    let mut fresh = Vec::new();
    for secret in mine {
        let id = KeyId::of_kem(&secret.public()?);
        for ((group, epoch), key) in open_with(&id, secret, &ring) {
            ring.insert(group, epoch, key);
            fresh.push((group, epoch));
        }
    }
    // Every key gets into the ring once, so this ends.
    while let Some((group, epoch)) = fresh.pop() {
        let (Some(named), Some(secret)) = (tree.key(&group, epoch), ring.get(&group, epoch)) else {
            continue;
        };
        let opened = open_with(&KeyId::of_kem(&named.public), secret, &ring);
        for ((group, epoch), key) in opened {
            ring.insert(group, epoch, key);
            fresh.push((group, epoch));
        }
    }
    Ok(Unlocked { ring, failed })
}

#[cfg(test)]
#[path = "tree_test.rs"]
mod tree_test;
