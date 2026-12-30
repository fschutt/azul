//! To which public key something is sealed now, and who has a claim to the key of a group.
//!
//! The device that wraps a key and the server that takes the wrap ask here, both of them, so they never
//! disagree about who is missing (planning/architecture.md section 5.6).
//!
//! *Example.* "Sales" has a new key. Anna is in it, but her laptop was stolen this morning and she has no new
//! key yet: she is [`NewestKey::Due`], nobody seals to her, and the server refuses a wrap for her old key. Ben
//! is [`NewestKey::Good`] with the id of his key. "Sales, Berlin" lies in "Sales" and gets a wrap for its key,
//! so its people need none of their own.

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{ChainSeq, GroupId, KeyId, MemberId, Stamp};
use azul_crypto::kem::KemPublic;

use crate::effective::{counts_for_everyone, GUEST_MEMBERSHIP_GOES_UP};
use crate::group_keys::GroupKeyNow;
use crate::member_keys::MemberKeyNow;
use crate::members::Member;
use crate::ops::GroupKind;
use crate::past::{NotReadSoFar, Then};
use crate::state::TeamState;

// A group in a group gets one wrap for all its people. If a guest were in his own group only, he would open
// the keys above it all the same, so each of the others would need a wrap of his own.
const _: () = assert!(
    GUEST_MEMBERSHIP_GOES_UP,
    "the wraps of a group's key go to the keys of the groups in it, guests and all"
);

/// Somebody whom a key is sealed to.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `KeysNow::of`, `KeysNow::receivers_of_group`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SealsTo {
    /// A person or an app.
    Member(MemberId),
    /// A group: whoever has its key opens it.
    Group(GroupId),
}

/// The key that something is sealed to now.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `KeysNow::of`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewestKey {
    /// This one, and no other. The id is the `recipient` of a wrapped key.
    Good {
        /// `KeyId::of_sealing` of the key.
        id: KeyId,
    },
    /// The newest one is in the hands of somebody who is out. Nobody seals to it, and the wrap is made when
    /// the next one is there.
    Due,
    /// There has not been one.
    NoneYet,
    /// Nobody would open it: the group has no members, or the member is not active.
    Nobody,
}

/// Whether somebody may have a key.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `KeysNow::claim_to_group`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// He may.
    Yes,
    /// He may not.
    No,
}

/// The keys of a team at one time.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `TeamState::keys_now`.
#[derive(Clone, Debug)]
pub struct KeysNow<'a> {
    state: &'a TeamState,
    newest: Then<'a>,
    now: Stamp,
    groups: BTreeMap<GroupId, GroupKeyNow<'a>>,
}

impl TeamState {
    /// The keys as they stand at `now`. A time before the newest entry counts as the time of that entry.
    ///
    /// # Errors
    ///
    /// [`NotReadSoFar`]: the entries that named the newest keys were not read here, for example because this
    /// state began at a checkpoint. That is no answer about any key.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the node when wraps come (SPACES-APPLY, TEAMLOG-APPLY), and the device that makes them
    /// (KEYS-IN).
    pub fn keys_now(&self, now: Stamp) -> Result<KeysNow<'_>, NotReadSoFar> {
        let place = self.head().map_or(ChainSeq::new(0), |head| head.seq);
        let newest = self.at_place(place)?;
        Ok(KeysNow {
            state: self,
            now: now.max(newest.stamp()),
            groups: self.group_keys_now(now)?,
            newest,
        })
    }
}

impl<'a> KeysNow<'a> {
    /// The key of this member or this group.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: whoever wraps the key of a space or of a group, and the node that checks the wrap.
    pub fn of(&self, whom: SealsTo) -> NewestKey {
        match whom {
            SealsTo::Member(member) => self.of_member(&member),
            SealsTo::Group(group) => match self.groups.get(&group) {
                Some(GroupKeyNow::Good(named)) => {
                    let public = &named.key.public;
                    NewestKey::Good {
                        id: KeyId::of_sealing(public.suite(), public.keys()),
                    }
                }
                Some(GroupKeyNow::Due(_)) => match self.state.group_key(&group) {
                    Some(_) => NewestKey::Due,
                    None => NewestKey::NoneYet,
                },
                Some(GroupKeyNow::NobodyIn) | None => NewestKey::Nobody,
            },
        }
    }

    /// The key itself, to seal something to it. `None`: nobody may seal to this member or this group now, and
    /// [`KeysNow::of`] says why.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the device that wraps the key of a space or of a group (KEYS-IN).
    pub fn public_key(&self, whom: SealsTo) -> Option<KemPublic> {
        match whom {
            SealsTo::Member(id) => {
                if !self.newest.is_active(&id, self.now) {
                    return None;
                }
                match self.state.member_key_now(&id) {
                    MemberKeyNow::Good { keys, .. } => {
                        let columns = keys.columns();
                        Some(KemPublic {
                            suite: columns.suite(),
                            bytes: columns.kem_pub().to_vec(),
                        })
                    }
                    MemberKeyNow::Due(_) | MemberKeyNow::NobodyThere => None,
                }
            }
            SealsTo::Group(id) => match self.groups.get(&id)? {
                GroupKeyNow::Good(named) => {
                    let public = &named.key.public;
                    Some(KemPublic {
                        suite: public.suite(),
                        bytes: public.keys().to_vec(),
                    })
                }
                GroupKeyNow::Due(_) | GroupKeyNow::NobodyIn => None,
            },
        }
    }

    fn of_member(&self, id: &MemberId) -> NewestKey {
        if !self.newest.is_active(id, self.now) {
            return NewestKey::Nobody;
        }
        match self.state.member_key_now(id) {
            MemberKeyNow::Good { keys, .. } => NewestKey::Good {
                id: KeyId::of_sealing(keys.columns().suite(), keys.columns().kem_pub()),
            },
            MemberKeyNow::Due(_) => NewestKey::Due,
            MemberKeyNow::NobodyThere => NewestKey::NoneYet,
        }
    }

    /// How the key of each group stands.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: whoever needs the reasons or the number, too.
    pub fn groups(&self) -> &BTreeMap<GroupId, GroupKeyNow<'a>> {
        &self.groups
    }

    /// Who gets a wrap of the key of a group: the members who are in it themselves, and the groups directly in
    /// it that have members. For the everyone group these are all people who are no guests. Empty for a group
    /// that is not there.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: `azlin_groupkeys::Shape` and `reconcile` (through KEYS-IN); the node, for a `group_rekey`,
    /// for a wrap that comes later, and for the list of those who have none yet.
    pub fn receivers_of_group(&self, group: &GroupId) -> Vec<SealsTo> {
        let groups = self.state.groups();
        if !groups.contains(group) {
            return Vec::new();
        }
        let direct = groups.members_of(group).into_iter().flatten().copied();
        let mut members: BTreeSet<MemberId> = direct
            .filter(|id| groups.role_in(group, id, self.now).is_some())
            .collect();
        match groups.kind_of(group) {
            GroupKind::Everyone => members.extend(
                self.state
                    .members()
                    .filter(|member| counts_for_everyone(member.kind, member.state, member.role))
                    .map(|member| member.id),
            ),
            GroupKind::Team | GroupKind::Department | GroupKind::Project => {}
        }
        members.retain(|id| self.newest.is_active(id, self.now));
        let below = groups.iter().filter(|below| below.parent == Some(*group));
        let below = below.filter(|below| match self.groups.get(&below.id) {
            Some(GroupKeyNow::Good(_) | GroupKeyNow::Due(_)) => true,
            Some(GroupKeyNow::NobodyIn) | None => false,
        });
        let below = below.map(|below| SealsTo::Group(below.id));
        let members = members.into_iter().map(SealsTo::Member);
        members.chain(below).collect()
    }

    /// Who gets the key of the names in the log, sealed to his own key: everybody who works here. A guest sees one folder and not who else
    /// is in the company, and an app has no use for names.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: the device that seals this key, and the node, for the list of those who have none yet.
    pub fn receivers_of_names(&self) -> impl Iterator<Item = MemberId> + '_ {
        let all = self.state.members().map(|member| member.id);
        all.filter(|id| self.claim_to_names(id) == Claim::Yes)
    }

    /// Whether a member may have the key of the names in the log.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: the node, before it takes a wrap of this key from him or for him.
    pub fn claim_to_names(&self, member: &MemberId) -> Claim {
        let counts = |member: &Member| counts_for_everyone(member.kind, member.state, member.role);
        let works_here = self.state.member(member).is_some_and(counts);
        if works_here && self.newest.is_active(member, self.now) {
            Claim::Yes
        } else {
            Claim::No
        }
    }

    /// Whether a member may have the key of a group: he is in it, or in a group below it.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the node, before it takes a wrap of this key from him or tells him who has none.
    pub fn claim_to_group(&self, member: &MemberId, group: &GroupId) -> Claim {
        let is_in = self.newest.is_active(member, self.now)
            && self.newest.groups_of(member, self.now).contains(group);
        if is_in {
            Claim::Yes
        } else {
            Claim::No
        }
    }
}
