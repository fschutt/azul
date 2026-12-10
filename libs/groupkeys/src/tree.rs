//! The public state of the key tree, and the secrets one holder has opened from it.
//!
//! [`KeyTree`] is public data: the current key of each group (epoch and public half) and every
//! wrap. It is what the registry stores. [`KeyRing`] is what one member has opened: the secrets of
//! the group keys that member reaches. It is never stored here and never sent.

use core::fmt;
use std::collections::BTreeMap;

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::Policy;

use crate::error::TreeError;
use crate::ids::{Epoch, GroupId, MemberId};
use crate::limits::{cap, TreeLimits};
use crate::wrap::{open_wrap, Slot, Wrap, WrapTo};

/// The current key of a group: its epoch and the public half.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRecord {
    /// The group.
    pub group: GroupId,
    /// The epoch of the current key.
    pub epoch: Epoch,
    /// The public half of the key.
    pub public: KemPublic,
}

/// The current keys and the wraps of all groups of one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyTree {
    pub(crate) current: BTreeMap<GroupId, KeyRecord>,
    pub(crate) wraps: BTreeMap<Slot, Wrap>,
}

fn slot_start(group: GroupId, epoch: Epoch) -> Slot {
    (group, epoch, WrapTo::Member(MemberId([0; 16])))
}

fn slot_end(group: GroupId, epoch: Epoch) -> Slot {
    (group, epoch, WrapTo::Group(GroupId([255; 16]), Epoch::LAST))
}

impl KeyTree {
    /// A tree without groups.
    #[must_use]
    pub fn new() -> KeyTree {
        KeyTree::default()
    }

    /// The tree of these stored rows: the current key of each group and all wraps.
    ///
    /// # Errors
    ///
    /// `BadRecord` for two keys of one group, two wraps in one slot, or a wrap of an epoch that
    /// is newer than the group's current one. `TooMany` over the caps.
    pub fn from_parts(
        keys: Vec<KeyRecord>,
        wraps: Vec<Wrap>,
        limits: &TreeLimits,
    ) -> Result<KeyTree, TreeError> {
        cap("groups", keys.len(), limits.max_groups)?;
        cap("wraps", wraps.len(), limits.max_wraps)?;
        let mut tree = KeyTree::new();
        for key in keys {
            if tree.current.insert(key.group, key).is_some() {
                return Err(TreeError::BadRecord("key-duplicate"));
            }
        }
        for wrap in wraps {
            if let Some(key) = tree.current.get(&wrap.group) {
                if wrap.epoch > key.epoch {
                    return Err(TreeError::BadRecord("wrap-from-the-future"));
                }
            }
            if tree.wraps.insert(wrap.slot(), wrap).is_some() {
                return Err(TreeError::BadRecord("wrap-duplicate"));
            }
        }
        Ok(tree)
    }

    /// The current key of a group.
    #[must_use]
    pub fn current(&self, group: &GroupId) -> Option<&KeyRecord> {
        self.current.get(group)
    }

    /// The current keys, in the order of the group ids.
    pub fn keys(&self) -> impl Iterator<Item = &KeyRecord> {
        self.current.values()
    }

    /// All wraps, in the order of their slots.
    pub fn wraps(&self) -> impl Iterator<Item = &Wrap> {
        self.wraps.values()
    }

    /// How many wraps there are.
    #[must_use]
    pub fn wrap_count(&self) -> usize {
        self.wraps.len()
    }

    /// The wraps of the key of a group at one epoch.
    pub fn wraps_at(&self, group: GroupId, epoch: Epoch) -> impl Iterator<Item = &Wrap> {
        self.wraps
            .range(slot_start(group, epoch)..=slot_end(group, epoch))
            .map(|(_, w)| w)
    }
}

/// The secrets one member has opened.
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

    /// The secret of a group key epoch.
    #[must_use]
    pub fn get(&self, group: &GroupId, epoch: Epoch) -> Option<&KemSecret> {
        self.keys.get(&(*group, epoch))
    }

    /// Whether the ring holds this key.
    #[must_use]
    pub fn has(&self, group: &GroupId, epoch: Epoch) -> bool {
        self.keys.contains_key(&(*group, epoch))
    }

    /// Adds a key. A key of the same group and epoch is replaced.
    pub fn insert(&mut self, group: GroupId, epoch: Epoch, key: KemSecret) {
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

    /// The epochs of a group the ring holds, oldest first.
    #[must_use]
    pub fn epochs_of(&self, group: &GroupId) -> Vec<Epoch> {
        self.keys
            .range((*group, Epoch::FIRST)..=(*group, Epoch::LAST))
            .map(|((_, e), _)| *e)
            .collect()
    }

    /// The groups the ring holds a key of, in the order of the ids.
    #[must_use]
    pub fn groups(&self) -> Vec<GroupId> {
        let mut out: Vec<GroupId> = self.keys.keys().map(|(g, _)| *g).collect();
        out.dedup();
        out
    }
}

/// A wrap that could not be opened, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    /// The slot of the wrap.
    pub slot: Slot,
    /// The code of the error ([`TreeError::code`], or the crypto crate's code).
    pub code: &'static str,
}

/// What [`unlock`] opened.
#[derive(Debug)]
pub struct Unlocked {
    /// The keys the member reaches.
    pub ring: KeyRing,
    /// The wraps that were for the member's path and did not open. A wrap that fails does not stop
    /// the others.
    pub failed: Vec<Failed>,
}

/// Opens everything one member reaches: first the wraps for the member, then, again and again,
/// the wraps for the child groups whose keys are open. A member of a child group so reaches the
/// parent. The old epochs that the tree still holds wraps of are opened too.
///
/// The walk is at most `max_depth + 2` rounds. A wrap that does not open is listed in `failed`.
/// It never makes the call fail.
#[must_use]
pub fn unlock(
    tree: &KeyTree,
    member: &MemberId,
    secret: &KemSecret,
    policy: &Policy,
    limits: &TreeLimits,
) -> Unlocked {
    let mut ring = KeyRing::new();
    let mut failed: Vec<Failed> = Vec::new();
    for wrap in tree
        .wraps
        .values()
        .filter(|w| w.to == WrapTo::Member(*member))
    {
        match open_wrap(policy, wrap, secret) {
            Ok(key) => ring.insert(wrap.group, wrap.epoch, key),
            Err(e) => failed.push(Failed {
                slot: wrap.slot(),
                code: code_of(&e),
            }),
        }
    }
    for _ in 0..limits.max_depth + 2 {
        let mut opened = Vec::new();
        for wrap in tree.wraps.values() {
            let WrapTo::Group(child, child_epoch) = wrap.to else {
                continue;
            };
            if ring.has(&wrap.group, wrap.epoch) || failed.iter().any(|f| f.slot == wrap.slot()) {
                continue;
            }
            let Some(child_key) = ring.get(&child, child_epoch) else {
                continue;
            };
            match open_wrap(policy, wrap, child_key) {
                Ok(key) => opened.push((wrap.group, wrap.epoch, key)),
                Err(e) => failed.push(Failed {
                    slot: wrap.slot(),
                    code: code_of(&e),
                }),
            }
        }
        if opened.is_empty() {
            break;
        }
        for (group, epoch, key) in opened {
            ring.insert(group, epoch, key);
        }
    }
    Unlocked { ring, failed }
}

fn code_of(e: &TreeError) -> &'static str {
    match e {
        TreeError::Crypto(c) => c.code(),
        other => other.code(),
    }
}

#[cfg(test)]
#[path = "tree_test.rs"]
mod tree_test;
