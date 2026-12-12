//! Brings the keys in line with the shape of the groups.
//!
//! The shape (who is in which group, which group is under which) comes from the team log. The tree
//! holds the wraps made so far. [`reconcile`] compares the two and does what is missing:
//!
//! * A group that has no key gets one (epoch 1).
//! * A wrap names somebody the shape no longer has in that group, a member who left, a child
//!   group that moved away or was deleted. That is access that must end. The group gets a new
//!   key (the next epoch), and so does every group above it, because the one who left could open
//!   the keys above through the old key. The groups beside it and below it are not touched.
//! * A wanted wrap is missing (a new member, a new child group). Any holder of the group's key
//!   makes it, from the secret in the holder's [`KeyRing`]. A call without that secret leaves it
//!   as `pending`. The next call by a holder does it.
//!
//! A new key is fresh randomness and is sealed to PUBLIC keys only: to the public keys of the
//! members and of the child groups. So a removal needs no secret of the groups it rekeys. Only
//! the people who cannot reach the rekeyed groups would be unable to do it, and nobody needs to.
//!
//! The call is all or nothing: on an error the tree and the ring are as they were.
//!
//! Cost of a removal: one key exchange per direct member and per child group of every group on
//! the path from the group to the top. The report lists the groups that were rekeyed, so the
//! layer above (the spaces granted to a group) can wrap its keys to the new epoch.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::policy::RuleUse;
use azul_crypto::{registry, CryptoError, Policy, Rng, SuiteId};

use crate::error::TreeError;
use crate::ids::{Epoch, GroupId, MemberId};
use crate::limits::{cap, TreeLimits};
use crate::shape::Shape;
use crate::tree::{KeyRecord, KeyRing, KeyTree};
use crate::wrap::{seal_key, KeyRef, Slot, Wrap, WrapTo};

/// What `reconcile` reads.
pub struct Inputs<'a> {
    /// The groups as they should be.
    pub shape: &'a Shape,
    /// The public key of each member. A member without a key gets no wrap and is `pending`.
    pub members: &'a BTreeMap<MemberId, KemPublic>,
    /// The crypto policy: the suites that may be written, and the rules of single peers.
    pub policy: &'a Policy,
    /// The caps.
    pub limits: &'a TreeLimits,
    /// The suite of new group keys. [`default_suite`] is the strongest.
    pub suite: SuiteId,
    /// Groups to rekey although the shape did not ask for it: a lost device, a scheduled
    /// rotation. The groups above are rekeyed with them.
    pub force_rekey: &'a [GroupId],
}

/// The suite a new group key has by default: the strongest recommended suite that seals.
///
/// # Errors
///
/// `Crypto(UnknownSuite)` when this build has no suite that can seal. It has.
pub fn default_suite() -> Result<SuiteId, TreeError> {
    registry::default_suite(false, true, false)
        .map(|s| s.id)
        .ok_or(TreeError::Crypto(CryptoError::UnknownSuite(0)))
}

/// A group that got a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rekeyed {
    /// The group.
    pub group: GroupId,
    /// The epoch it had.
    pub from: Epoch,
    /// The epoch it has now.
    pub to: Epoch,
}

/// Why a wrap was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingWhy {
    /// The member has no public key yet.
    NoMemberKey,
    /// The caller holds no secret of this group's current key, so it cannot seal it to anybody.
    /// A holder of the key does it.
    NoGroupSecret,
    /// The child group has no key yet.
    NoChildKey,
    /// The policy refuses the suite of the recipient's key (the code is the policy's). A peer
    /// rule for the member would allow it.
    Refused(&'static str),
    /// The recipient's public key is not usable: it is not valid, or its suite is one this build
    /// does not know.
    BadKey,
}

impl PendingWhy {
    /// A stable code for logs and the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            PendingWhy::NoMemberKey => "pending-no-member-key",
            PendingWhy::NoGroupSecret => "pending-no-group-secret",
            PendingWhy::NoChildKey => "pending-no-child-key",
            PendingWhy::Refused(_) => "pending-suite-refused",
            PendingWhy::BadKey => "pending-bad-key",
        }
    }
}

/// A wrap that is wanted and was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The group whose key it would hold.
    pub group: GroupId,
    /// Who it is for.
    pub to: WrapTo,
    /// Why not.
    pub why: PendingWhy,
}

/// What one `reconcile` did. The registry stores `keys` and `added` and deletes `retired`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Groups that got their first key.
    pub created: Vec<GroupId>,
    /// Groups that got a new epoch, the deepest first.
    pub rekeyed: Vec<Rekeyed>,
    /// Groups that had a key and are gone from the shape.
    pub dropped: Vec<GroupId>,
    /// The new current keys (the public halves), for `created` and `rekeyed`.
    pub keys: Vec<KeyRecord>,
    /// The wraps made, in the order of their slots.
    pub added: Vec<Wrap>,
    /// The wraps that named somebody with no claim any more. The tree has dropped them. A store
    /// may delete them too. They cannot take back a key that was already opened.
    pub retired: Vec<Slot>,
    /// The wraps that are wanted and not made.
    pub pending: Vec<Pending>,
    /// The uses of a peer rule: a member got a wrap under a weaker suite. Log them and show them.
    pub weaker: Vec<RuleUse>,
}

impl Report {
    /// Whether the call changed nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
            && self.rekeyed.is_empty()
            && self.dropped.is_empty()
            && self.added.is_empty()
            && self.retired.is_empty()
    }
}

struct NewKey {
    epoch: Epoch,
    public: KemPublic,
    secret: KemSecret,
}

/// The wraps a group should have at its current epoch, given the keys the children have.
fn wanted(
    shape: &Shape,
    group: &GroupId,
    child_epoch: &dyn Fn(&GroupId) -> Epoch,
) -> BTreeSet<WrapTo> {
    let mut out = BTreeSet::new();
    if let Some(members) = shape.members(group) {
        out.extend(members.iter().map(|m| WrapTo::Member(*m)));
    }
    out.extend(
        shape
            .children(group)
            .map(|c| WrapTo::Group(c, child_epoch(&c))),
    );
    out
}

/// The wraps made so far in one call.
struct Work<'a> {
    inputs: &'a Inputs<'a>,
    added: BTreeMap<Slot, Wrap>,
    pending: Vec<Pending>,
    weaker: Vec<RuleUse>,
}

impl Work<'_> {
    /// Seals `key` to `to`. A recipient without a key, a suite the policy refuses and a key that
    /// is not valid leave the wrap `pending`. A failed random source or a cap is an error.
    fn make(
        &mut self,
        key: &KeyRef<'_>,
        to: WrapTo,
        to_public: Option<&KemPublic>,
        rng: &mut dyn Rng,
    ) -> Result<(), TreeError> {
        let Some(to_public) = to_public else {
            let why = if matches!(to, WrapTo::Member(_)) {
                PendingWhy::NoMemberKey
            } else {
                PendingWhy::NoChildKey
            };
            self.pending.push(Pending {
                group: key.group,
                to,
                why,
            });
            return Ok(());
        };
        cap(
            "wraps-per-plan",
            self.added.len() + 1,
            self.inputs.limits.max_plan_wraps,
        )?;
        match seal_key(self.inputs.policy, key, to, to_public, rng) {
            Ok(made) => {
                self.weaker.extend(made.weaker);
                self.added.insert(made.wrap.slot(), made.wrap);
            }
            Err(CryptoError::Refused(d)) => self.pending.push(Pending {
                group: key.group,
                to,
                why: PendingWhy::Refused(d.code),
            }),
            Err(
                CryptoError::BadKey(_)
                | CryptoError::Malformed(_)
                | CryptoError::UnknownSuite(_)
                | CryptoError::Unsupported { .. },
            ) => self.pending.push(Pending {
                group: key.group,
                to,
                why: PendingWhy::BadKey,
            }),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }
}

/// Brings `tree` in line with `inputs.shape`. `ring` is what the caller has opened: the secrets
/// it can seal from. New keys are added to the ring.
///
/// # Errors
///
/// `UnknownGroup` (a group in `force_rekey` that is not in the shape), `EpochOverflow`,
/// `TooMany` (`wraps-per-plan`, `wraps`), `Crypto` (`Rng`: the random source failed; `Refused`:
/// the policy does not let the new keys be written under `inputs.suite`). On an error nothing
/// has changed.
pub fn reconcile(
    tree: &mut KeyTree,
    ring: &mut KeyRing,
    inputs: &Inputs<'_>,
    rng: &mut dyn Rng,
) -> Result<Report, TreeError> {
    let shape = inputs.shape;
    let key_suite = registry::suite(inputs.suite)?;
    inputs.policy.admit_produce(key_suite, None)?;

    // What does the shape want, and what does the tree have?
    let epoch_of = |g: &GroupId| tree.current.get(g).map_or(Epoch::FIRST, |k| k.epoch);
    let mut report = Report::default();
    let mut extra: BTreeSet<Slot> = BTreeSet::new();
    let mut created: BTreeSet<GroupId> = BTreeSet::new();
    let mut roots: BTreeSet<GroupId> = BTreeSet::new();
    let mut dropped: Vec<GroupId> = Vec::new();
    for (group, key) in &tree.current {
        if !shape.contains(group) {
            dropped.push(*group);
            extra.extend(tree.wraps_at(*group, key.epoch).map(Wrap::slot));
        }
    }
    for group in shape.groups() {
        let Some(key) = tree.current.get(&group) else {
            created.insert(group);
            continue;
        };
        let want = wanted(shape, &group, &epoch_of);
        for wrap in tree.wraps_at(group, key.epoch) {
            if !want.contains(&wrap.to) {
                extra.insert(wrap.slot());
                roots.insert(group);
            }
        }
    }
    for group in inputs.force_rekey {
        if !shape.contains(group) {
            return Err(TreeError::UnknownGroup(*group));
        }
        if tree.current.contains_key(group) {
            roots.insert(*group);
        }
    }

    // The groups that get a new key: the new ones, and each root with every group above it.
    let mut rekey: BTreeSet<GroupId> = BTreeSet::new();
    for root in &roots {
        rekey.extend(shape.path_up(root)?);
    }
    let fresh: BTreeSet<GroupId> = rekey.union(&created).copied().collect();

    // The keys, all drawn before anything is sealed. The group ids are in order, so the draws are
    // in a fixed order.
    let mut new_keys: BTreeMap<GroupId, NewKey> = BTreeMap::new();
    for group in &fresh {
        let epoch = match tree.current.get(group) {
            Some(key) => key.epoch.next()?,
            None => Epoch::FIRST,
        };
        let (public, secret) = kem_keygen(inputs.suite, rng)?;
        new_keys.insert(
            *group,
            NewKey {
                epoch,
                public,
                secret,
            },
        );
    }

    // The wraps. `public_of_child` is the key a wrap to a child group is sealed to: the child's new
    // key when it has one, else its current key.
    let child_epoch = |g: &GroupId| {
        new_keys
            .get(g)
            .map(|k| k.epoch)
            .or_else(|| tree.current.get(g).map(|k| k.epoch))
            .unwrap_or(Epoch::FIRST)
    };
    let child_public = |g: &GroupId| {
        new_keys
            .get(g)
            .map(|k| &k.public)
            .or_else(|| tree.current.get(g).map(|k| &k.public))
    };
    let mut work = Work {
        inputs,
        added: BTreeMap::new(),
        pending: Vec::new(),
        weaker: Vec::new(),
    };
    // The key a wrap is sealed to: a member's, or a child group's current one.
    let recipient = |to: &WrapTo| -> Option<&KemPublic> {
        match to {
            WrapTo::Member(m) => inputs.members.get(m),
            WrapTo::Group(g, _) => child_public(g),
        }
    };

    for group in &fresh {
        let Some(new) = new_keys.get(group) else {
            continue;
        };
        let key = KeyRef {
            group: *group,
            epoch: new.epoch,
            secret: &new.secret,
            public: &new.public,
        };
        for to in wanted(shape, group, &child_epoch) {
            work.make(&key, to, recipient(&to), &mut *rng)?;
        }
    }
    // The groups that keep their key and lack a wrap: a new member, a new child group.
    for group in shape.groups() {
        let Some(current) = tree.current.get(&group) else {
            continue;
        };
        if fresh.contains(&group) {
            continue;
        }
        let have: BTreeSet<WrapTo> = tree.wraps_at(group, current.epoch).map(|w| w.to).collect();
        let missing: Vec<WrapTo> = wanted(shape, &group, &child_epoch)
            .difference(&have)
            .copied()
            .collect();
        if missing.is_empty() {
            continue;
        }
        let Some(secret) = ring.get(&group, current.epoch) else {
            work.pending
                .extend(missing.into_iter().map(|to| Pending {
                    group,
                    to,
                    why: PendingWhy::NoGroupSecret,
                }));
            continue;
        };
        let key = KeyRef {
            group,
            epoch: current.epoch,
            secret,
            public: &current.public,
        };
        for to in missing {
            work.make(&key, to, recipient(&to), &mut *rng)?;
        }
    }
    let Work {
        added,
        pending,
        weaker,
        ..
    } = work;

    // Everything worked. Check the size of the result, then change the tree.
    cap(
        "wraps",
        tree.wraps.len().saturating_sub(extra.len()) + added.len(),
        inputs.limits.max_wraps,
    )?;
    for slot in &extra {
        tree.wraps.remove(slot);
    }
    for group in &dropped {
        tree.current.remove(group);
    }
    for (group, new) in new_keys {
        let from = tree.current.get(&group).map(|k| k.epoch);
        let record = KeyRecord {
            group,
            epoch: new.epoch,
            public: new.public,
        };
        report.keys.push(record.clone());
        match from {
            Some(from) => report.rekeyed.push(Rekeyed {
                group,
                from,
                to: new.epoch,
            }),
            None => report.created.push(group),
        }
        tree.current.insert(group, record);
        ring.insert(group, new.epoch, new.secret);
    }
    // The deepest first, then by id. A rekey of the deepest group is what the others are sealed to.
    let mut depth: BTreeMap<GroupId, usize> = BTreeMap::new();
    for r in &report.rekeyed {
        depth.insert(r.group, shape.depth_of(&r.group)?);
    }
    let depth_of = |g: &GroupId| depth.get(g).copied().unwrap_or(0);
    report.rekeyed.sort_by(|a, b| {
        depth_of(&b.group)
            .cmp(&depth_of(&a.group))
            .then(a.group.cmp(&b.group))
    });
    for (slot, wrap) in added {
        tree.wraps.insert(slot, wrap.clone());
        report.added.push(wrap);
    }
    report.dropped = dropped;
    report.retired = extra.into_iter().collect();
    report.pending = pending;
    report.weaker = weaker;
    Ok(report)
}

#[cfg(test)]
#[path = "reconcile_test.rs"]
mod reconcile_test;
