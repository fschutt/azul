//! Makes the keys and wraps that are missing.
//!
//! Three things come in, and each has one source:
//!
//! * who is in which group, and which group is in which ([`Shape`]): from the team log;
//! * how the key of each group stands ([`Stands`]) and which key each member has ([`MemberKey`]): from the
//!   team log too;
//! * which wraps are there ([`KeyTree`]): from the server.
//!
//! **Only the log says that a group needs a new key.** *Example.* Bob is taken out of "sales". A hacked server
//! deletes the wrap with his name, so that nobody misses him in the list. That changes nothing here: the entry
//! that took him out makes the key due. And a wrap for somebody who is not in the group makes no key due.
//!
//! [`reconcile`] does two things:
//!
//! * A group with [`Stands::MakeNext`] gets its next key. The key is fresh randomness and is sealed to public
//!   keys only, so the administrator who takes Bob out makes it in the same go, also when he is not in the
//!   group himself.
//! * A group whose key is good gets the wraps that are missing: a new member, a member with a new key, a group
//!   that has a new key. Only somebody who has the key of the group can make them.
//!
//! **Nobody seals to a key that is due itself.** Anna's laptop is stolen, and she has no new key yet. The new
//! key of "sales" is made and wrapped to the others. Anna gets it when her own new key is there: until then she
//! is [`PendingWhy::MemberKeyDue`].
//!
//! The call makes everything or changes nothing. It never deletes: what may go is said by
//! [`may_go`](crate::retire::may_go), after the new keys count.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use azlin_keys::strong::hierarchy::new_group_key;
use azlin_keys::strong::{Signer, StrongError};
use azlin_keys::{Entropy, Epoch, GroupId, KeyId, MemberId};
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::{registry, CryptoError, Policy, SuiteId};

use crate::error::TreeError;
use crate::limits::{cap, TreeLimits};
use crate::shape::Shape;
use crate::tree::{KeyRecord, KeyRing, KeyTree};
use crate::wrap::{seal_key, KeyRef, Wrap};

/// The key of a member as the team log has it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberKey {
    /// This one.
    Good(KemPublic),
    /// The member needs a new one first: a device of his was taken out, and whoever has it has the key.
    Due,
}

/// How the key of a group stands in the team log, and who makes the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// It is good. Only missing wraps are made.
    Good,
    /// This device makes the next one, because it is due, or because an administrator wants it. Its person
    /// may sign `group_rekey` for the group.
    MakeNext,
    /// It is due, and somebody else has to make the next one.
    DueElsewhere,
    /// Nobody is in the group, so it needs no key now.
    NobodyIn,
}

/// What `reconcile` reads.
pub struct Inputs<'a> {
    /// The groups as they should be.
    pub shape: &'a Shape,
    /// The key of each member. Somebody who is not in the list has none.
    pub members: &'a BTreeMap<MemberId, MemberKey>,
    /// How the key of each group stands. Every group of the shape is in it.
    pub groups: &'a BTreeMap<GroupId, Stands>,
    /// The crypto policy: the suites that may be written.
    pub policy: &'a Policy,
    /// The caps.
    pub limits: &'a TreeLimits,
    /// The suite of new keys. [`default_suite`] is the strongest.
    pub suite: SuiteId,
    /// The device that makes the keys and wraps. It signs each wrap.
    pub signer: Signer<'a>,
}

/// The suite of a new group key: the strongest recommended suite that seals.
///
/// # Errors
///
/// `Keys` when this build has no suite that can seal. It has.
pub fn default_suite() -> Result<SuiteId, TreeError> {
    registry::default_suite(false, true, false)
        .map(|s| s.id)
        .ok_or(TreeError::from(CryptoError::UnknownSuite(0)))
}

/// Who gets the key of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Receiver {
    /// A direct member.
    Member(MemberId),
    /// A group in it. Its members open its key first and this one with it.
    Group(GroupId),
}

/// Why a wrap was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingWhy {
    /// The member has no key.
    NoMemberKey,
    /// The member needs a new key first.
    MemberKeyDue,
    /// The group that would get the wrap needs a new key first.
    ChildKeyDue,
    /// The group itself needs a new key first, and somebody else makes it.
    GroupKeyDue,
    /// This device does not have the key of the group, so it cannot give it to anybody. Whoever has it does.
    NoGroupSecret,
    /// The policy does not seal to a key of this suite (the code is the policy's).
    Refused(&'static str),
    /// The key of the receiver is none, or this build does not know its suite.
    BadKey,
}

impl PendingWhy {
    /// A stable code for logs and the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            PendingWhy::NoMemberKey => "pending-no-member-key",
            PendingWhy::MemberKeyDue => "pending-member-key-due",
            PendingWhy::ChildKeyDue => "pending-child-key-due",
            PendingWhy::GroupKeyDue => "pending-group-key-due",
            PendingWhy::NoGroupSecret => "pending-no-group-secret",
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
    pub to: Receiver,
    /// Why not.
    pub why: PendingWhy,
}

/// What one `reconcile` made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The new keys, the deepest group first: one entry `group_rekey` for each, in this order.
    pub keys: Vec<KeyRecord>,
    /// The wraps, those of the new keys first and in the order of `keys`.
    pub wraps: Vec<Wrap>,
    /// The wraps that are wanted and not made.
    pub pending: Vec<Pending>,
    /// Groups that got no next key although this device makes it, because nobody could have opened it yet.
    /// Their keys are still due.
    pub not_made: Vec<GroupId>,
}

impl Report {
    /// Whether the call made neither a key nor a wrap.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.wraps.is_empty()
    }

    /// The report in parts, each of which goes to the server as one change: at most `most_keys` entries and
    /// `most_wraps` wraps (4 and 1,000 in azlin/1). A key never comes after a key that is sealed to it, and no
    /// wrap comes before its key.
    ///
    /// *Example.* A group with 2,500 people gets a new key. The first part has the key and 1,000 wraps, the
    /// second one 1,000 wraps and no key, the third one 500.
    #[must_use]
    pub fn parts(&self, most_keys: usize, most_wraps: usize) -> Vec<Part<'_>> {
        let (most_keys, most_wraps) = (most_keys.max(1), most_wraps.max(1));
        let mut parts: Vec<Part<'_>> = Vec::new();
        let mut now = Part::default();
        let mut rest = self.wraps.as_slice();
        for key in &self.keys {
            let of_key = |wrap: &Wrap| (wrap.group, wrap.epoch) == (key.group, key.epoch);
            let count = rest.iter().take_while(|wrap| of_key(wrap)).count();
            let (own, later) = rest.split_at(count);
            rest = later;
            let first = own.len().min(most_wraps);
            if now.keys.len() == most_keys || now.wraps.len() + first > most_wraps {
                parts.push(std::mem::take(&mut now));
            }
            now.keys.push(key);
            for wrap in own {
                if now.wraps.len() == most_wraps {
                    parts.push(std::mem::take(&mut now));
                }
                now.wraps.push(wrap);
            }
        }
        for wrap in rest {
            if now.wraps.len() == most_wraps {
                parts.push(std::mem::take(&mut now));
            }
            now.wraps.push(wrap);
        }
        if !now.keys.is_empty() || !now.wraps.is_empty() {
            parts.push(now);
        }
        parts
    }
}

/// One change for the server ([`Report::parts`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part<'a> {
    /// The new keys that it names, in the order of the entries.
    pub keys: Vec<&'a KeyRecord>,
    /// The wraps in it.
    pub wraps: Vec<&'a Wrap>,
}

/// A key that this run makes.
pub(crate) struct NewKey {
    epoch: Epoch,
    public: KemPublic,
    secret: KemSecret,
}

/// The key that a receiver has, or why something cannot be sealed to it now.
pub(crate) type Found<'a> = Result<&'a KemPublic, PendingWhy>;

/// Everybody who gets the key of a group: its direct members and the groups in it that have members. `new`
/// are the keys that this run has made so far.
pub(crate) fn receivers<'a>(
    tree: &'a KeyTree,
    inputs: &Inputs<'a>,
    group: &GroupId,
    new: &'a BTreeMap<GroupId, NewKey>,
) -> Vec<(Receiver, Found<'a>)> {
    let members = inputs.shape.members(group).into_iter().flatten();
    let members = members.map(|member| {
        let found = match inputs.members.get(member) {
            Some(MemberKey::Good(public)) => Ok(public),
            Some(MemberKey::Due) => Err(PendingWhy::MemberKeyDue),
            None => Err(PendingWhy::NoMemberKey),
        };
        (Receiver::Member(*member), found)
    });
    let groups = inputs.shape.children(group).filter_map(|child| {
        let found = match (new.get(&child), inputs.groups.get(&child)) {
            (Some(key), _) => Ok(&key.public),
            (None, Some(Stands::Good)) => {
                let named = tree.current(&child).map(|key| &key.public);
                named.ok_or(PendingWhy::ChildKeyDue)
            }
            (None, Some(Stands::NobodyIn)) => return None,
            (None, Some(Stands::MakeNext | Stands::DueElsewhere) | None) => {
                Err(PendingWhy::ChildKeyDue)
            }
        };
        Some((Receiver::Group(child), found))
    });
    members.chain(groups).collect()
}

/// Seals one key to these receivers, except to those in `have`. A receiver whose key does not work is pending.
/// A failed random source or a cap is an error.
fn seal_all(
    inputs: &Inputs<'_>,
    key: &KeyRef<'_>,
    receivers: &[(Receiver, Found<'_>)],
    have: &dyn Fn(&KeyId) -> bool,
    report: &mut Report,
    ent: &mut dyn Entropy,
) -> Result<(), TreeError> {
    for (to, found) in receivers {
        let why = match found {
            Ok(public) if have(&KeyId::of_kem(public)) => continue,
            Ok(public) => {
                let most = inputs.limits.max_plan_wraps;
                cap("wraps-per-plan", report.wraps.len() + 1, most)?;
                match seal_key(inputs.policy, key, public, &inputs.signer, &mut *ent) {
                    Ok(wrap) => {
                        report.wraps.push(wrap);
                        continue;
                    }
                    Err(StrongError::Crypto(CryptoError::Refused(refused))) => {
                        PendingWhy::Refused(refused.code)
                    }
                    Err(StrongError::Crypto(
                        CryptoError::BadKey(_)
                        | CryptoError::Malformed(_)
                        | CryptoError::UnknownSuite(_)
                        | CryptoError::Unsupported { .. },
                    )) => PendingWhy::BadKey,
                    Err(error) => return Err(error.into()),
                }
            }
            Err(why) => *why,
        };
        report.pending.push(Pending {
            group: key.group,
            to: *to,
            why,
        });
    }
    Ok(())
}

/// Makes the keys and wraps that are missing. `ring` is what this device has opened. After the call the tree
/// and the ring are as they will be when the entries of [`Report::keys`] count. If the server refuses them,
/// both are thrown away and read again.
///
/// # Errors
///
/// `NoAnswer` (a group of the shape whose key nobody has said how it stands, or a good one that the log does
/// not name), `EpochOverflow`, `TooMany` (`wraps-per-plan`, `wraps`), `Keys` (the random source failed, or the
/// policy does not write keys of `inputs.suite`). On an error the tree and the ring are as they were.
pub fn reconcile(
    tree: &mut KeyTree,
    ring: &mut KeyRing,
    inputs: &Inputs<'_>,
    ent: &mut dyn Entropy,
) -> Result<Report, TreeError> {
    let shape = inputs.shape;
    inputs
        .policy
        .admit_produce(registry::suite(inputs.suite)?, None)?;

    // The deepest first: a key is sealed to the keys of the groups in it.
    let mut order = Vec::with_capacity(shape.len());
    for group in shape.groups() {
        order.push((Reverse(shape.depth_of(&group)?), group));
    }
    order.sort();

    let mut report = Report::default();
    let mut new_keys: BTreeMap<GroupId, NewKey> = BTreeMap::new();
    for (_, group) in order {
        let stands = *inputs
            .groups
            .get(&group)
            .ok_or(TreeError::NoAnswer(group))?;
        let current = tree.current(&group);
        let receivers = receivers(tree, inputs, &group, &new_keys);
        let nobody_gets = |why: PendingWhy, report: &mut Report| {
            let pending = receivers.iter().map(|(to, found)| Pending {
                group,
                to: *to,
                why: found.err().unwrap_or(why),
            });
            report.pending.extend(pending);
        };
        match stands {
            Stands::NobodyIn => {}
            Stands::DueElsewhere => nobody_gets(PendingWhy::GroupKeyDue, &mut report),
            Stands::Good => {
                let Some(key) = current else {
                    return Err(TreeError::NoAnswer(group));
                };
                let have = |id: &KeyId| tree.wraps.contains_key(&(group, key.epoch, *id));
                match ring.get(&group, key.epoch) {
                    Some(secret) => {
                        let key = KeyRef {
                            group,
                            epoch: key.epoch,
                            secret,
                        };
                        seal_all(inputs, &key, &receivers, &have, &mut report, &mut *ent)?;
                    }
                    None => report
                        .pending
                        .extend(receivers.iter().filter_map(|(to, found)| {
                            let why = match found {
                                Ok(public) if have(&KeyId::of_kem(public)) => return None,
                                Ok(_) => PendingWhy::NoGroupSecret,
                                Err(why) => *why,
                            };
                            Some(Pending {
                                group,
                                to: *to,
                                why,
                            })
                        })),
                }
            }
            Stands::MakeNext => {
                let epoch = match current {
                    Some(key) => key.epoch.next().ok_or(TreeError::EpochOverflow)?,
                    None => Epoch::FIRST,
                };
                let (public, secret) = new_group_key(inputs.suite, &mut *ent)?;
                let key = KeyRef {
                    group,
                    epoch,
                    secret: &secret,
                };
                let before = report.wraps.len();
                seal_all(inputs, &key, &receivers, &|_| false, &mut report, &mut *ent)?;
                // A key that nobody can open would be lost with this device.
                if report.wraps.len() == before {
                    report.not_made.push(group);
                    continue;
                }
                drop(receivers);
                report.keys.push(KeyRecord {
                    group,
                    epoch,
                    public: public.clone(),
                });
                let new = NewKey {
                    epoch,
                    public,
                    secret,
                };
                new_keys.insert(group, new);
            }
        }
    }

    // The wraps of the new keys first, in the order of the keys. The sort keeps the order of the rest.
    let place = |wrap: &Wrap| {
        let mut keys = report.keys.iter();
        let found = keys.position(|key| (key.group, key.epoch) == (wrap.group, wrap.epoch));
        found.unwrap_or(usize::MAX)
    };
    let mut wraps: Vec<(usize, Wrap)> = Vec::with_capacity(report.wraps.len());
    let mut last: Option<((GroupId, Epoch), usize)> = None;
    for wrap in &report.wraps {
        let of = (wrap.group, wrap.epoch);
        let at = match last {
            Some((before, at)) if before == of => at,
            Some(_) | None => place(wrap),
        };
        last = Some((of, at));
        wraps.push((at, wrap.clone()));
    }
    wraps.sort_by_key(|(at, _)| *at);
    report.wraps = wraps.into_iter().map(|(_, wrap)| wrap).collect();

    // Everything worked. Check the size of the result, then change the tree and the ring.
    let all = tree.wraps.len() + report.wraps.len();
    cap("wraps", all, inputs.limits.max_wraps)?;
    for key in &report.keys {
        tree.named.insert((key.group, key.epoch), key.clone());
    }
    for wrap in &report.wraps {
        tree.wraps.insert(wrap.slot(), wrap.clone());
    }
    for (group, new) in new_keys {
        ring.insert(group, new.epoch, new.secret);
    }
    Ok(report)
}

#[cfg(test)]
#[path = "reconcile_test.rs"]
mod reconcile_test;
