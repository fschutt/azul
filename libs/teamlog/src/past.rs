//! What the log said at an earlier place (planning/architecture.md section 5.9 "The team log and the space
//! chains", section 5.6 "Key rotation" and section 5.3).
//!
//! [`TeamState`] says how the team stands now. Three questions are about an earlier place:
//!
//! - An entry of a space's log says "looked up at place 41 of the team log". Could its author write there
//!   (`azlin_spaces::Writers`)?
//! - A new key of a space names place 41. Was anybody taken out after it ([`Then::taken_out_after`])?
//! - A device reads a member list that is a year old. Who was in the group "sales" when that entry was made
//!   ([`TeamState::last_place_before`], then [`TeamState::at_place`])?
//!
//! So the state keeps, for each member, device, group and membership, the places at which it changed and
//! what held from there on. That is a few dozen bytes for a change; the entry itself is some thousands. The
//! keys are not kept a second time: a device keeps its keys for ever, and a removed one stays in the state.
//!
//! **A place that was not read is an answer of its own** ([`NotReadSoFar`]) and never "he was no member".
//!
//! **Time.** Four things happen without an entry: a membership of a group comes to its end, a project comes to
//! its end day (for everybody but its owner), an app expires, and an order that waited begins to count.
//! Whoever asks gives the time, and [`Then::stamp`] is the earliest one that fits the place.
//!
//! Example for the last one: entry 10 removes the owner Bob, and it counts from Friday. An entry of a space
//! that names place 40 was Bob's right on Thursday and is not on Saturday, although entry 41 came on Sunday.
//!
//! The past is no part of the state hash. It says nothing that the entries do not say, so whoever has read them
//! needs no hash of it. A past that comes with a state fetched for a checkpoint is the word of whoever sent it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_policy::{clamp, effective, Policy, PolicyPatch};
use azlin_seams::{ChainSeq, DeviceId, GroupId, MemberId, MemberKind, Stamp};

use crate::apply::Actor;
use crate::devices::{DeviceState, PublicKeys};
use crate::effective::{counts_for_everyone, goes_up, upwards};
use crate::effects::RegistryDelta;
use crate::group_keys::GroupKeys;
use crate::groups::{GroupFacts, Groups, MemberFacts, Until};
use crate::member_keys::MemberKeys;
use crate::members::MemberState;
use crate::ops::{GroupKind, Op};
use crate::roles::{is_admin_class, outranks, Role};
use crate::settle::{held, settled_to};
use crate::state::TeamState;
use crate::waiting::{WaitEnd, Waiting};

/// One thing in the log: each place where it changed, and what held from there on until the next one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Line<T>(Vec<(ChainSeq, T)>);

impl<T> Default for Line<T> {
    fn default() -> Line<T> {
        Line(Vec::new())
    }
}

impl<T: PartialEq> Line<T> {
    fn changes(&mut self, place: ChainSeq, now: T) {
        if self.0.last().is_none_or(|(_, before)| *before != now) {
            self.0.push((place, now));
        }
    }

    /// What held after the entry at `place`; `None` when there was nothing yet.
    fn at(&self, place: ChainSeq) -> Option<&T> {
        let after = self.0.partition_point(|(since, _)| *since <= place);
        let (_, held) = self.0.get(after.checked_sub(1)?)?;
        Some(held)
    }
}

/// Whether a member was in a group itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direct {
    In(MemberFacts),
    /// Not any more.
    Out,
}

/// A member at one place of the log.
///
/// Implements planning/architecture.md section 5.3 (`reg_member.state`, `role`).
///
/// Caller: `Then::member`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberThen {
    /// Its state.
    pub state: MemberState,
    /// Its role in the account.
    pub role: Role,
}

/// A device at one place of the log.
///
/// Implements planning/architecture.md section 5.3 (`reg_device`).
///
/// Caller: `Then::device`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceThen<'a> {
    /// The member it belongs to. That never changes.
    pub member: MemberId,
    /// Its keys. They never change either.
    pub keys: &'a PublicKeys,
    /// In its hold, active or revoked.
    pub state: DeviceState,
    /// When it was taken out, if it was since: the leader's stamp of that entry. The time that its signer
    /// gave can lie days before it, when a phone had no network, and until the stamp the node has taken what
    /// the device wrote. A later "it never counted" would leave a log that nobody can read past that entry.
    pub taken_out: Option<Stamp>,
}

impl DeviceThen<'_> {
    /// Whether something counts that the device signed when the log stood at this place. `now` is the clock
    /// of whoever asks, and no stamp of the log: a hacked server could put a stamp ahead and end a hold
    /// with it.
    ///
    /// A device that administrators enrolled waits for its hold to end, and no entry of the log says when
    /// that is. Until then the answer is [`Counts::NotBefore`]. When somebody takes the device out before
    /// that, what it signed in its hold never counts.
    ///
    /// Example: a thief gets an administrator to let in a second laptop "of Anna" on Monday at noon, and
    /// signs an entry with it in the evening. Until Wednesday at noon nobody takes that entry. Anna sees
    /// the notice on Tuesday and takes the laptop out, so nobody takes it on Thursday either.
    ///
    /// Implements planning/architecture.md section 7.5 (notice and hold) and section 5.9.
    ///
    /// Caller: `azlin_spaces::Writers`.
    pub fn counts(&self, now: Stamp) -> Counts {
        match self.state {
            DeviceState::Active => Counts::Yes,
            DeviceState::Revoked => Counts::No,
            DeviceState::Pending { hold_until } => match self.taken_out {
                Some(taken_out) if taken_out <= hold_until => Counts::No,
                Some(_) | None if now < hold_until => Counts::NotBefore(hold_until),
                Some(_) | None => Counts::Yes,
            },
        }
    }
}

/// Whether something counts that a device signed.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `DeviceThen::counts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    /// Yes.
    Yes,
    /// Not before this time, when the hold of the device ends. Then ask again.
    NotBefore(Stamp),
    /// No, and it never will: the device was taken out.
    No,
}

/// Somebody lost something with one entry: a member or a device was taken out or locked, a member left a
/// group or got an earlier end there, a group went to another place in the tree, or a project got an end
/// day or an earlier one.
///
/// Whether a right in a space went with it depends on the grants of that space. Example: Bob leaves
/// "sales", and in the space "plans" he has a grant of his own.
///
/// Implements planning/architecture.md section 5.6 (what a removal costs).
///
/// Caller: `Then::taken_out_after`; `azlin-spaces` asks it before it takes a new key of a space, and to
/// find out that one is due.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// The place of the entry.
    pub at: ChainSeq,
    /// Who lost something.
    pub by: LostBy,
    /// The groups, those above them included.
    pub groups: BTreeSet<GroupId>,
    /// The leader's time from which it was lost.
    pub since: Stamp,
}

/// Who lost something with an entry.
///
/// Implements planning/architecture.md section 5.6 (what a removal costs).
///
/// Caller: `Loss::by`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostBy {
    /// This member, and everything: it was suspended or taken out.
    Member(MemberId),
    /// One device of a member. Whoever has the device could do everything that the member can, and the
    /// member may go on with another one.
    Device {
        /// The member.
        member: MemberId,
        /// The device that was taken out.
        device: DeviceId,
    },
    /// This member, and only the groups that the loss names.
    InGroups(MemberId),
    /// Everybody who was in this group or in one below it, and only the groups that the loss names. The
    /// owner of a project loses nothing on its end day, so whoever asks compares what each of them had
    /// before the entry and after it.
    Below(GroupId),
    /// This member has other ways back in now. Whoever has the old paper code may have the member's key, and
    /// with it everything that the member can open. The member loses no right.
    Ways(MemberId),
}

/// What an order that waits will do to a member, unless somebody stops it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Will {
    Be(MemberState),
    Have(Role),
}

impl Will {
    /// Whether it takes something from somebody who stood so when it was asked for.
    fn takes_from(self, had: &MemberThen) -> bool {
        match self {
            Will::Be(MemberState::Suspended | MemberState::Removed) => true,
            Will::Be(MemberState::Active | MemberState::Invited | MemberState::Pending) => false,
            Will::Have(role) => outranks(had.role, role),
        }
    }
}

/// An order about a member that did not count at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Coming {
    /// The entry with the order.
    asked: ChainSeq,
    /// From when on it counts.
    from: Stamp,
    will: Will,
    /// The first place at which it is no longer to be looked at: somebody stopped it there, or from there
    /// on the row of the member says it.
    over: Option<ChainSeq>,
}

impl Coming {
    fn is_there_at(&self, place: ChainSeq) -> bool {
        self.asked <= place && self.over.is_none_or(|over| place < over)
    }
}

/// This state has not read as far as the place that was asked for. That says nothing about anybody.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `TeamState::at_place`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("place {asked} of the team log is not read here")]
pub struct NotReadSoFar {
    /// The place.
    pub asked: ChainSeq,
}

/// In whose name somebody can get at a space, and for how long.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reach {
    /// Whose reach it is; `None` when nobody is there who could get at anything.
    whose: Option<LostBy>,
    groups: BTreeMap<GroupId, Until>,
}

impl Reach {
    /// What everybody in this group and below it can get at through these groups.
    fn below(group: GroupId, groups: impl IntoIterator<Item = GroupId>, until: Until) -> Reach {
        Reach {
            whose: Some(LostBy::Below(group)),
            groups: groups.into_iter().map(|id| (id, until)).collect(),
        }
    }
}

/// Everything that changed, with its places. See the module documentation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Past {
    /// The leader's stamp of every entry, in the order of the places. The stamps never fall.
    stamps: Vec<(ChainSeq, Stamp)>,
    members: BTreeMap<MemberId, Line<MemberThen>>,
    devices: BTreeMap<DeviceId, Line<DeviceState>>,
    /// The group above each group.
    parents: BTreeMap<GroupId, Line<Option<GroupId>>>,
    facts: BTreeMap<GroupId, Line<GroupFacts>>,
    memberships: BTreeMap<MemberId, BTreeMap<GroupId, Line<Direct>>>,
    /// The orders about each member that waited, in the order of their entries.
    coming: BTreeMap<MemberId, Vec<Coming>>,
    policy: Line<Policy>,
    patches: BTreeMap<GroupId, Line<Option<PolicyPatch>>>,
    losses: Vec<Loss>,
    pub(crate) member_keys: MemberKeys,
    pub(crate) group_keys: GroupKeys,
}

impl Past {
    /// Notes what the entry at `place` changed. `said` is the time that its signer gave, and `groups` are the
    /// groups after it.
    pub(crate) fn note(
        &mut self,
        place: ChainSeq,
        stamp: Stamp,
        said: Stamp,
        changes: &[RegistryDelta],
        groups: &Groups,
    ) {
        self.stamps.push((place, stamp));
        self.note_changes(place, stamp, said, changes, groups);
    }

    /// Notes changes that count from `place` on. For the entry at `place`, and for an order whose wait was
    /// over before that entry came.
    pub(crate) fn note_changes(
        &mut self,
        place: ChainSeq,
        stamp: Stamp,
        said: Stamp,
        changes: &[RegistryDelta],
        groups: &Groups,
    ) {
        for change in changes {
            match change {
                RegistryDelta::Member(member) => {
                    self.member_keys.note(place, stamp, member);
                    let now = MemberThen {
                        state: member.state,
                        role: member.role,
                    };
                    let line = self.members.entry(member.id).or_default();
                    line.changes(place, now);
                }
                RegistryDelta::Device(device) => {
                    let line = self.devices.entry(device.id).or_default();
                    line.changes(place, device.state);
                }
                RegistryDelta::Group(group) => {
                    let line = self.parents.entry(group.id).or_default();
                    line.changes(place, group.parent);
                }
                RegistryDelta::GroupFacts { group, .. } => {
                    let line = self.facts.entry(*group).or_default();
                    line.changes(place, groups.facts_of(group));
                }
                RegistryDelta::GroupMember { group, member, .. }
                | RegistryDelta::GroupRole { group, member, .. } => {
                    let is_in = groups
                        .groups_of(member)
                        .is_some_and(|all| all.contains(group));
                    let now = if is_in {
                        Direct::In(groups.member_facts(group, member))
                    } else {
                        Direct::Out
                    };
                    let of_member = self.memberships.entry(*member).or_default();
                    of_member.entry(*group).or_default().changes(place, now);
                }
                RegistryDelta::AccountPolicy { policy, .. } => {
                    self.policy.changes(place, policy.clone());
                }
                RegistryDelta::GroupPolicy { group, patch } => {
                    let line = self.patches.entry(*group).or_default();
                    line.changes(place, patch.clone());
                }
                RegistryDelta::GroupKey { group, key, .. } => {
                    self.group_keys.note(place, stamp, said, *group, key);
                }
                RegistryDelta::AccountGenesis { .. }
                | RegistryDelta::AccountDeleted { .. }
                | RegistryDelta::RecoveryWays { .. }
                | RegistryDelta::PolicyEpoch(_)
                | RegistryDelta::AccountEscrow { .. }
                | RegistryDelta::AccountAudit { .. }
                | RegistryDelta::AccountEntitlement(_)
                | RegistryDelta::Revocation { .. }
                | RegistryDelta::Delegation { .. }
                | RegistryDelta::EscrowOpen(_)
                | RegistryDelta::EscrowOpenStopped(_)
                | RegistryDelta::DeviceRefused(_)
                | RegistryDelta::DeviceName { .. }
                | RegistryDelta::Waiting(_)
                | RegistryDelta::WaitingOver { .. } => {}
            }
        }
    }

    /// Notes what somebody had before the entry at `place` and does not have after it, or not as long. An
    /// earlier end counts now, because on that day there is no entry.
    pub(crate) fn note_loss(
        &mut self,
        place: ChainSeq,
        since: Stamp,
        before: &Reach,
        after: &Reach,
    ) {
        let Some(whose) = before.whose else {
            return;
        };
        let shorter = |(id, until): &(&GroupId, &Until)| after.groups.get(*id) < Some(*until);
        let groups: BTreeSet<GroupId> = before
            .groups
            .iter()
            .filter(shorter)
            .map(|(id, _)| *id)
            .collect();
        let by = match (whose, after.whose) {
            (LostBy::Member(member), Some(_)) => LostBy::InGroups(member),
            (by, _) => by,
        };
        let is_out = matches!(by, LostBy::Member(_) | LostBy::Device { .. });
        if is_out || !groups.is_empty() {
            self.losses.push(Loss {
                at: place,
                by,
                groups,
                since,
            });
        }
    }

    /// Notes that a member got other ways back in, in the place of older ones.
    pub(crate) fn note_new_ways(
        &mut self,
        place: ChainSeq,
        since: Stamp,
        member: MemberId,
        reach: &Reach,
    ) {
        self.losses.push(Loss {
            at: place,
            by: LostBy::Ways(member),
            groups: reach.groups.keys().copied().collect(),
            since,
        });
    }

    /// Everything that was lost after `place`, oldest first.
    pub(crate) fn losses_after(&self, place: ChainSeq) -> impl Iterator<Item = &Loss> {
        let from = self.losses.partition_point(|loss| loss.at <= place);
        self.losses.get(from..).unwrap_or(&[]).iter()
    }

    /// Notes an order that waits, when it is about the state or the role of a member.
    pub(crate) fn note_waiting(&mut self, waiting: &Waiting) {
        let (member, will) = match &waiting.order {
            Op::MemberRemove { member } => (*member, Will::Be(MemberState::Removed)),
            Op::MemberSuspend { member } => (*member, Will::Be(MemberState::Suspended)),
            Op::MemberResume { member } => (*member, Will::Be(MemberState::Active)),
            Op::MemberRole { member, role, .. } => (*member, Will::Have(*role)),
            _ => return,
        };
        self.coming.entry(member).or_default().push(Coming {
            asked: waiting.place.seq,
            from: waiting.counts_from,
            will,
            over: None,
        });
    }

    /// The order of the entry `asked` is over from `place` on: it was stopped, or it counts and the row of
    /// the member says it.
    ///
    /// Somebody who names a place before the stop is judged by the order, as far as it takes something away. An order
    /// that would have given something never counted for anybody. Example: entry 41 would bring Bob back on Friday, and
    /// entry 42 stops it. On Saturday his laptop signs something and says that it has read up to 41. It does not count.
    pub(crate) fn note_waiting_over(&mut self, asked: ChainSeq, how: WaitEnd, place: ChainSeq) {
        let counted = match how {
            WaitEnd::Counts => true,
            WaitEnd::Stopped
            | WaitEnd::DeviceOut
            | WaitEnd::NotAllowedAnyMore
            | WaitEnd::Replaced => false,
        };
        for (member, line) in &mut self.coming {
            let had = self.members.get(member).and_then(|line| line.at(asked));
            line.retain(|coming| {
                coming.asked != asked
                    || counted
                    || had.is_some_and(|had| coming.will.takes_from(had))
            });
            for coming in line {
                if coming.asked == asked {
                    coming.over = Some(place);
                }
            }
        }
    }

    /// See [`crate::settle_and_hold`]: a wait that is open at `until` has no end in this copy.
    pub(crate) fn hold_the_waits(&mut self, until: Stamp) {
        for coming in self.coming.values_mut().flatten() {
            coming.from = held(coming.from, until);
        }
        for line in self.devices.values_mut() {
            for (_, state) in &mut line.0 {
                if let DeviceState::Pending { hold_until } = state {
                    *hold_until = held(*hold_until, until);
                }
            }
        }
    }

    /// The time of the order came, and it was not allowed any more. So it never counted for anybody.
    pub(crate) fn note_never_counted(&mut self, asked: ChainSeq) {
        for line in self.coming.values_mut() {
            line.retain(|coming| coming.asked != asked);
        }
    }
}

impl TeamState {
    /// What the subject of an op can get at. Asked before the entry and after it, the difference is what
    /// the entry took away. An op that takes nothing from anybody has no subject here.
    fn reach_of(&self, op: &Op, now: Stamp) -> Reach {
        match op {
            Op::MemberRole { member, .. }
            | Op::MemberSuspend { member }
            | Op::MemberRemove { member }
            | Op::GroupMember { member, .. }
            | Op::GroupRole { member, .. } => self.reach_of_member(member, now),
            // `reaches_of` asks for each device of its own.
            Op::DeviceRemove { .. } => Reach::default(),
            // Everybody below it loses the groups that were above it.
            Op::GroupMove { group, .. } => {
                Reach::below(*group, self.with_those_above(group), Until::Always)
            }
            // A day that is set, or moved to an earlier one, ends the time of everybody in the project but
            // its owner.
            Op::GroupState { group, .. } => {
                let until = self.groups().facts_of(group).until();
                Reach::below(*group, self.with_those_above(group), until)
            }
            // The everyone group holds people without a row for each of them.
            Op::GroupKind { group, .. } => match self.groups().kind_of(group) {
                GroupKind::Everyone => Reach::below(*group, [*group], Until::Always),
                GroupKind::Team | GroupKind::Department | GroupKind::Project => Reach::default(),
            },
            Op::Genesis { .. }
            | Op::DeviceAdd { .. }
            | Op::MemberInvite { .. }
            | Op::MemberJoin { .. }
            | Op::MemberResume { .. }
            | Op::MemberManaged { .. }
            | Op::GroupCreate { .. }
            | Op::PolicySet { .. }
            | Op::EscrowSet { .. }
            | Op::AuditKeySet { .. }
            | Op::AdminQuorumSet { .. }
            | Op::EscrowOpen { .. }
            | Op::Delegate { .. }
            | Op::Entitlement { .. }
            | Op::App { .. }
            | Op::GroupRename { .. }
            | Op::Rename { .. }
            | Op::DeviceRefuse { .. }
            | Op::MemberRekey { .. }
            | Op::GroupRekey { .. }
            | Op::PasskeysSet { .. }
            | Op::RecoverySet { .. }
            | Op::Stop { .. }
            | Op::AccountDelete => Reach::default(),
            Op::OrderCarry { order } => self.reach_of(&order.says().op, now),
        }
    }

    /// Everything that this op may take away, before it is applied: one reach for the member or the group it
    /// is about, and one for each device of a `device_remove`.
    ///
    /// Caller: `apply`, `settle`.
    pub(crate) fn reaches_of(&self, op: &Op, by: &Actor, now: Stamp) -> Vec<Reach> {
        match op {
            Op::DeviceRemove { which, .. } => self
                .devices_hit_by(which, by, now)
                .iter()
                .map(|device| self.reach_of_device(device, now))
                .collect(),
            other => vec![self.reach_of(other, now)],
        }
    }

    /// The same reach as `before`, now that the op is applied.
    ///
    /// Caller: `apply`.
    pub(crate) fn reach_again(&self, op: &Op, before: &Reach, now: Stamp) -> Reach {
        match before.whose {
            Some(LostBy::Device { device, .. }) => self.reach_of_device(&device, now),
            Some(LostBy::Member(_) | LostBy::InGroups(_) | LostBy::Below(_) | LostBy::Ways(_))
            | None => self.reach_of(op, now),
        }
    }

    /// Whoever has the device could do everything that the member can. A device that waits could do nothing
    /// yet: it gets no key before its wait is over.
    fn reach_of_device(&self, id: &DeviceId, now: Stamp) -> Reach {
        match self.device(id) {
            Some(found) if found.state.is_active_at(now) => {
                let its_device = LostBy::Device {
                    member: found.member,
                    device: *id,
                };
                let mut reach = self.reach_of_member(&found.member, now);
                reach.whose = reach.whose.map(|_the_member| its_device);
                reach
            }
            Some(_) | None => Reach::default(),
        }
    }

    pub(crate) fn reach_of_member(&self, id: &MemberId, now: Stamp) -> Reach {
        let member = match self.member(id) {
            Some(member) if member.state == MemberState::Active => member,
            Some(_) | None => return Reach::default(),
        };
        let mut reach = Reach {
            whose: Some(LostBy::Member(*id)),
            groups: BTreeMap::new(),
        };
        for direct in self.groups().groups_of(id).into_iter().flatten() {
            let until = match self.groups().time_in(direct, id) {
                Some(until) if until.holds_at(now) => until,
                Some(_) | None => continue,
            };
            // Of several ways to a group the one that lasts longest counts.
            for group in self.with_those_above(direct) {
                let held = reach.groups.entry(group).or_insert(until);
                *held = until.max(*held);
            }
        }
        if counts_for_everyone(member.kind, member.state, member.role) {
            let everyone = self.everyone_group();
            reach
                .groups
                .extend(everyone.map(|group| (group, Until::Always)));
        }
        reach
    }

    /// The group and all groups above it.
    fn with_those_above(&self, group: &GroupId) -> impl Iterator<Item = GroupId> {
        let parent = |id: &GroupId| self.groups().get(id)?.parent;
        upwards([*group], true, parent).into_keys()
    }

    /// The team as it stood after the entry at `place`.
    ///
    /// # Errors
    ///
    /// [`NotReadSoFar`]: this state has not come to that place.
    ///
    /// Implements planning/architecture.md section 5.9 (an entry of a space's log is looked up at a place
    /// of the team log).
    ///
    /// Caller: `azlin_spaces::Writers`; the node and the device where they answer for an earlier place
    /// (SPACES-APPLY).
    pub fn at_place(&self, place: ChainSeq) -> Result<Then<'_>, NotReadSoFar> {
        let stamps = &self.past.stamps;
        match stamps.binary_search_by_key(&place, |(at, _)| *at) {
            Ok(index) => match stamps.get(index) {
                Some((_, stamp)) => Ok(Then {
                    state: self,
                    place,
                    stamp: *stamp,
                }),
                None => Err(NotReadSoFar { asked: place }),
            },
            Err(_) => Err(NotReadSoFar { asked: place }),
        }
    }

    /// The leader's stamp of every entry, oldest first.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin_spaces::Writers::still`.
    pub fn stamps(&self) -> impl DoubleEndedIterator<Item = Stamp> + '_ {
        self.past.stamps.iter().map(|(_, stamp)| *stamp)
    }

    /// The dates on which something of this member ends by itself, or has ended: a membership of a group
    /// with an end, a project that it was in, an app, and the end of a wait after which the member is
    /// suspended, removed or in another role. No entry of the log comes on such a day. A date that was changed
    /// later is among them, and so are the day of a project that the member owns and a wait that was stopped.
    /// So whoever takes one from here asks [`Then::groups_of`] before it and at it.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_group_member.expires_at`, `reg_group.ends_at`)
    /// and section 5.6.
    ///
    /// Caller: `azlin_spaces::Writers`.
    pub fn ends_of(&self, id: &MemberId) -> BTreeSet<Stamp> {
        let mut ends = BTreeSet::new();
        for (group, line) in self.past.memberships.get(id).into_iter().flatten() {
            ends.extend(line.0.iter().filter_map(|(_, direct)| match direct {
                Direct::In(facts) => facts.end_to_show(),
                Direct::Out => None,
            }));
            let of_group = self.past.facts.get(group).into_iter();
            let days = of_group.flat_map(|line| &line.0);
            ends.extend(days.filter_map(|(_, facts)| facts.end_to_show()));
        }
        let app = self
            .member(id)
            .and_then(|member| member.app.as_ref()?.expires_at);
        ends.extend(app);
        let coming = self.past.coming.get(id).into_iter().flatten();
        ends.extend(coming.map(|coming| coming.from));
        ends
    }

    /// The place of the last entry that the leader stamped before `stamp`; `None` when there is none. A
    /// device that checks an old member list of a space answers for each entry with the team at this place.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the check of an old member list (SPACES-APPLY).
    pub fn last_place_before(&self, stamp: Stamp) -> Option<ChainSeq> {
        let stamps = &self.past.stamps;
        let after = stamps.partition_point(|(_, at)| *at < stamp);
        stamps.get(after.checked_sub(1)?).map(|(place, _)| *place)
    }
}

impl TeamState {
    /// Everybody who lost something after `place` and before `time`, oldest first.
    ///
    /// It counts the orders that waited too, whether an entry came after them or not. Example: entry 10 takes
    /// Bob out from Friday on, and the newest entry is 40. Somebody asks on Saturday what was lost after 35.
    /// Bob is in the answer, and he is in it as well on Monday, when the log has an entry 41.
    ///
    /// Implements planning/architecture.md section 5.6 (what a removal costs).
    ///
    /// Caller: `azlin_spaces::AccountView::taken_out_until` (SPACES-APPLY).
    pub fn taken_out_until(&self, place: ChainSeq, time: Stamp) -> Vec<Loss> {
        let settled = settled_to(self, time);
        let after = settled.past.losses_after(place);
        after.filter(|loss| loss.since < time).cloned().collect()
    }

    /// Every place at which this member changed, oldest first, and what held from there on.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin_guest_proof`, for the entries that show to a guest who somebody is.
    pub fn places_of_member(
        &self,
        id: &MemberId,
    ) -> impl DoubleEndedIterator<Item = (ChainSeq, MemberThen)> + '_ {
        let line = self.past.members.get(id).into_iter();
        line.flat_map(|line| line.0.iter().copied())
    }

    /// Every place at which this device changed, oldest first, and its state from there on.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin_guest_proof`.
    pub fn places_of_device(
        &self,
        id: &DeviceId,
    ) -> impl DoubleEndedIterator<Item = (ChainSeq, DeviceState)> + '_ {
        let line = self.past.devices.get(id).into_iter();
        line.flat_map(|line| line.0.iter().copied())
    }

    /// Every place at which the membership of this member in this group itself began, changed or ended.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin_guest_proof`.
    pub fn places_in_group(
        &self,
        member: &MemberId,
        group: &GroupId,
    ) -> impl DoubleEndedIterator<Item = ChainSeq> + '_ {
        let groups = self.past.memberships.get(member);
        let line = groups.and_then(|groups| groups.get(group)).into_iter();
        line.flat_map(|line| line.0.iter().map(|(place, _)| *place))
    }

    /// Every place at which the group itself changed: it was made, went to another place in the tree, or got
    /// another kind, state or end.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin_guest_proof`.
    pub fn places_of_group(&self, group: &GroupId) -> BTreeSet<ChainSeq> {
        let above = self.past.parents.get(group).into_iter();
        let above = above.flat_map(|line| line.0.iter().map(|(place, _)| *place));
        let facts = self.past.facts.get(group).into_iter();
        let facts = facts.flat_map(|line| line.0.iter().map(|(place, _)| *place));
        above.chain(facts).collect()
    }
}

/// The team at one place of its log ([`TeamState::at_place`]).
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `azlin_spaces::Writers`, SPACES-APPLY.
#[derive(Clone, Copy, Debug)]
pub struct Then<'a> {
    state: &'a TeamState,
    place: ChainSeq,
    stamp: Stamp,
}

impl<'a> Then<'a> {
    /// The place.
    pub fn place(&self) -> ChainSeq {
        self.place
    }

    /// The leader's stamp of the entry at this place: the earliest time at which the team stood so.
    pub fn stamp(&self) -> Stamp {
        self.stamp
    }

    /// The member as the entries up to this place say it; `None` when the log did not have it yet. An order
    /// that waited is not in it: [`Then::member_at`] asks for the time too.
    pub fn member(&self, id: &MemberId) -> Option<MemberThen> {
        let line = self.state.past.members.get(id)?;
        line.at(self.place).copied()
    }

    /// The member at `now`, for somebody who had read the log up to this place.
    ///
    /// Example: entry 10 removes the owner Bob from Friday on. At place 40 he is active on Thursday and
    /// removed on Saturday, and with a `stop` in entry 20 he is active on both days.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `Then::is_active`, `Then::groups_of`.
    pub fn member_at(&self, id: &MemberId, now: Stamp) -> Option<MemberThen> {
        let mut member = self.member(id)?;
        let coming = self.state.past.coming.get(id).into_iter().flatten();
        let mut counts: Vec<&Coming> = coming
            .filter(|coming| coming.is_there_at(self.place) && coming.from <= now)
            .collect();
        counts.sort_by_key(|coming| (coming.from, coming.asked));
        for coming in counts {
            match coming.will {
                Will::Be(state) => member.state = state,
                Will::Have(role) => member.role = role,
            }
        }
        Some(member)
    }

    /// Whether the member could act at `now`: it had joined, was neither suspended nor removed, and an app
    /// had not come to its end.
    pub fn is_active(&self, id: &MemberId, now: Stamp) -> bool {
        let joined = self
            .member_at(id, now)
            .is_some_and(|member| member.state == MemberState::Active);
        let ends = self
            .state
            .member(id)
            .and_then(|member| member.app.as_ref()?.expires_at);
        joined && ends.is_none_or(|ends| now < ends)
    }

    /// How many people were an active owner or admin at `now`. An app is none, whatever it may do.
    ///
    /// Example: the rule of a company asks for two admins, and one of its two leaves on Friday. On Saturday the
    /// answer is one, and what needs an admin then needs only the one who is there.
    ///
    /// Implements planning/architecture.md section 5.10 (row `admin_quorum`).
    ///
    /// Caller: `azlin_spaces::AccountView::admins`.
    pub fn admins(&self, now: Stamp) -> usize {
        let people = self
            .state
            .members()
            .filter(|member| member.kind == MemberKind::Person);
        let is_an_admin = |id: &MemberId| {
            let then = self.member_at(id, now);
            self.is_active(id, now) && then.is_some_and(|then| is_admin_class(then.role))
        };
        people.filter(|member| is_an_admin(&member.id)).count()
    }

    /// The device; `None` when the log did not have it yet.
    pub fn device(&self, id: &DeviceId) -> Option<DeviceThen<'a>> {
        let state = *self.state.past.devices.get(id)?.at(self.place)?;
        let device = self.state.device(id)?;
        Some(DeviceThen {
            member: device.member,
            keys: &device.keys,
            state,
            taken_out: device.revoked_at,
        })
    }

    /// Whether the group existed.
    pub fn has_group(&self, id: &GroupId) -> bool {
        self.above(id).is_some()
    }

    fn facts_of(&self, id: &GroupId) -> GroupFacts {
        let line = self.state.past.facts.get(id);
        let held = line.and_then(|line| line.at(self.place));
        held.map_or_else(GroupFacts::default, |facts| *facts)
    }

    /// The group above this one, if the group existed.
    fn above(&self, id: &GroupId) -> Option<&Option<GroupId>> {
        self.state.past.parents.get(id)?.at(self.place)
    }

    /// The groups that the member was in at `now`, directly or through nesting, sorted by id. The same
    /// rules as [`TeamState::effective_groups`]. Empty for a member that was not active.
    pub fn groups_of(&self, id: &MemberId, now: Stamp) -> Vec<GroupId> {
        let past = &self.state.past;
        let Some(member) = self.member_at(id, now) else {
            return Vec::new();
        };
        if member.state != MemberState::Active {
            return Vec::new();
        }
        let direct = past.memberships.get(id).into_iter().flatten();
        let direct = direct.filter_map(|(group, line)| match line.at(self.place)? {
            Direct::In(facts) => {
                let until = facts.until(&self.facts_of(group));
                until.holds_at(now).then_some(*group)
            }
            Direct::Out => None,
        });
        let mut groups = upwards(direct, goes_up(member.role), |group| *self.above(group)?);
        let kind = self.state.member(id).map(|member| member.kind);
        if kind.is_some_and(|kind| counts_for_everyone(kind, member.state, member.role)) {
            let mut all = past.facts.keys();
            let found = all.find(|group| self.facts_of(group).kind == GroupKind::Everyone);
            groups.extend(found.map(|group| (*group, 0)));
        }
        groups.into_keys().collect()
    }

    /// The policy that held for a member at `now`: of the account and of every group that he was in, the
    /// strictest value of each rule.
    ///
    /// Example: in March one admin was enough to give a space a new manager, and in June the team asks for
    /// two. Whoever reads the entry of March again asks the rules of March.
    ///
    /// Implements planning/architecture.md section 5.10 and section 5.9.
    ///
    /// Caller: the check of an old member list of a space.
    pub fn policy_for(&self, id: &MemberId, now: Stamp) -> Policy {
        let past = &self.state.past;
        let held = past.policy.at(self.place).cloned();
        let account = held.unwrap_or_else(|| self.state.policy().clone());
        let groups = self.groups_of(id, now).into_iter();
        groups.fold(account.clone(), |strictest, group| {
            clamp(&strictest, &effective(&account, &self.patches_of(&group)))
        })
    }

    /// The patches from the top group down to this one.
    fn patches_of(&self, group: &GroupId) -> Vec<&'a PolicyPatch> {
        let past = &self.state.past;
        let above = upwards([*group], true, |group| *self.above(group)?);
        let mut path: Vec<(GroupId, usize)> = above.into_iter().collect();
        path.sort_by_key(|(_, steps)| std::cmp::Reverse(*steps));
        path.into_iter()
            .filter_map(|(group, _)| past.patches.get(&group)?.at(self.place)?.as_ref())
            .collect()
    }

    /// Everybody who lost something after `place` and not after the place of this view, oldest first.
    ///
    /// Implements planning/architecture.md section 5.6 (a new key names a place of the team log).
    ///
    /// Caller: `azlin_spaces::AccountView::taken_out_after` (SPACES-APPLY, TEAMLOG-APPLY).
    pub fn taken_out_after(&self, place: ChainSeq) -> impl Iterator<Item = &'a Loss> + 'a {
        let last = self.place;
        let later = self.state.past.losses_after(place);
        later.take_while(move |loss| loss.at <= last)
    }
}
