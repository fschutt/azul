//! When an order counts: the column `person` of the table (`authority.rs`), and the order of section 7.5 for a
//! device and a set of ways back in (planning/architecture.md section 5.9 and section 7.5).
//!
//! Example: an owner makes Carl an admin. With his passkey Carl is one at once. Without it the entry waits for 24
//! hours, because a program on the owner's computer could have sent it, and everybody who sees the notice in time
//! can stop it.

use super::*;
use crate::change::MOST_ENTRIES_OF_A_CHANGE;
use crate::devices::EnrolledBy;
use crate::members::KeyStands;
use crate::order::{wait_of, who_wins, Standing, Wins, A_DAY, ONE_DEVICE_ALONE};
use crate::waiting::Waiting;

/// The most orders of one person that may wait at the same time.
const MOST_WAITING: usize = 64;

/// Whether the signer used a passkey.
pub(super) fn seen(c: &Ctx<'_>) -> Seen {
    match c.signer_member() {
        Some(signer) if c.has_person(&signer.id) => Seen::ByThePerson,
        Some(_) | None => Seen::ByNobody,
    }
}

/// Whether everybody used a passkey whose signature the order needs. `counted` are the members whose signatures
/// it needed beside the signer's.
pub(super) fn everybody_was_seen(c: &Ctx<'_>, counted: &[MemberId]) -> Seen {
    if counted.is_empty() {
        return seen(c);
    }
    let mut people: BTreeSet<MemberId> = counted.iter().copied().collect();
    people.extend(c.signer_member().map(|signer| signer.id));
    enough_were_seen(c, &people)
}

fn enough_were_seen(c: &Ctx<'_>, people: &BTreeSet<MemberId>) -> Seen {
    let seen = people.iter().filter(|id| c.has_person(id)).count();
    if seen >= usize::from(needed(c).get()) {
        Seen::ByThePerson
    } else {
        Seen::ByNobody
    }
}

/// Everybody whose signature beside the signer's counted: the devices of the `counted` members, and for a set of
/// ways the ways that the person has now. A second device of the signer is nobody else: an order that a stolen
/// phone gave, with a laptop of the thief beside it, ends when the phone is out.
pub(super) fn helpers(c: &Ctx<'_>, counted: &[MemberId]) -> Vec<CosignedBy> {
    let is_a_set = matches!(c.op, Op::RecoverySet { .. });
    let signer = c.actor().member();
    let counts = |by: &&CosignedBy| match by {
        CosignedBy::Device { device } => c.state.device(device).is_some_and(|device| {
            counted.contains(&device.member)
                && Some(device.member) != signer
                && device.state.is_active_at(c.now)
        }),
        CosignedBy::Recovery { member, way } => is_a_set && signs_along(c, member, *way),
    };
    c.cosigners.iter().filter(counts).copied().collect()
}

fn is_about(c: &Ctx<'_>, member: &MemberId) -> bool {
    whom_it_is_about(c.state, c.op) == Some(*member)
}

/// Whether this way back in of the person counts beside his device: nobody who stands higher has stopped it.
fn signs_along(c: &Ctx<'_>, member: &MemberId, way: Way) -> bool {
    let set = c
        .state
        .member(member)
        .and_then(|found| found.recovery.as_ref());
    is_about(c, member) && set.is_some_and(|set| set.barred_until(way, c.now).is_none())
}

/// The members above the person who signed a set of ways along, when they are enough together to let somebody in;
/// otherwise none. The signer is the person himself, and he does not count.
pub(super) fn enough_above(c: &Ctx<'_>) -> Vec<MemberId> {
    let Some(about) = whom_it_is_about(c.state, c.op) else {
        return Vec::new();
    };
    match c.state.policy_for(&about, c.now).device_approval {
        azlin_policy::DeviceApproval::SelfOrQuorum => {}
        azlin_policy::DeviceApproval::SelfOnly => return Vec::new(),
    }
    let above = counted_cosigners(c);
    let signers: Vec<Signatory> = above
        .iter()
        .map(|(device, member)| signatory(member, device))
        .collect();
    match enough(c, QuorumClass::QuorumEnrollment, &signers) {
        Ok(()) => {
            let members: BTreeSet<MemberId> = above.iter().map(|(_, member)| member.id).collect();
            members.into_iter().collect()
        }
        Err(_) => Vec::new(),
    }
}

/// The ways of the person that signed a set of ways along.
fn ways_beside(c: &Ctx<'_>) -> Vec<Way> {
    let ways = c.cosigners.iter().filter_map(|by| match by {
        CosignedBy::Recovery { member, way } if signs_along(c, member, *way) => Some(*way),
        CosignedBy::Recovery { .. } | CosignedBy::Device { .. } => None,
    });
    ways.collect()
}

/// Where those stand together who sign a set of ways.
pub(super) fn standing_of_the_set(c: &Ctx<'_>, counted: &[MemberId]) -> Standing {
    let of_ways = ways_beside(c).into_iter().map(Standing::of_way).max();
    let of_people = if counted.is_empty() {
        None
    } else {
        Some(match above_were_seen(c, counted) {
            Seen::ByThePerson => Standing::Above,
            Seen::ByNobody => Standing::NobodySeen,
        })
    };
    of_ways.max(of_people).unwrap_or(Standing::OneDevice)
}

/// Whether enough of those above used a passkey. The person himself does not count among them.
fn above_were_seen(c: &Ctx<'_>, counted: &[MemberId]) -> Seen {
    enough_were_seen(c, &counted.iter().copied().collect())
}

/// When the order counts. `counted` are the members whose signatures beside the signer's it needed.
pub(super) fn when(c: &Ctx<'_>, counted: &[MemberId]) -> Result<When, Refusal> {
    let person = row(c.name()).person.of(facts(c));
    let when = match person {
        Person::Never => When::AtOnce,
        Person::PersonIfAny => if_any(c)?,
        Person::PersonOrDay => match everybody_was_seen(c, counted) {
            Seen::ByThePerson => When::AtOnce,
            Seen::ByNobody => after(c, A_DAY)?,
        },
        Person::PersonAndWait(wait) => {
            asks_for_everybody(c, counted)?;
            after(c, wait)?
        }
        Person::PersonAndWaitOfThePolicy => {
            asks_for_everybody(c, counted)?;
            until_it_may_be_opened(c)?
        }
        Person::ByTheOrder => by_the_order(c, counted)?,
    };
    if when != When::AtOnce {
        let by = c.actor();
        let his = c.state.waiting().filter(|waiting| match by.member() {
            Some(member) => waiting.by.member() == Some(member),
            None => waiting.by == by,
        });
        if his.count() >= MOST_WAITING {
            return Err(limit("orders of one person that wait"));
        }
    }
    Ok(when)
}

/// Whether an order whose wait is over waited as long as the column asks for today. `c` is the case as it stands at
/// the end of the wait.
///
/// Example: a program on the computer of an owner removes the admin Bob, without a passkey. That is 24 hours. An
/// hour later Bob becomes an owner, and the removal of an owner takes a passkey and 48 hours. So the next day it
/// does not count.
///
/// The length of the wait says whether passkeys were used: an order that takes passkeys and a wait was never let
/// into the log without them, and one that came without them waited for 24 hours and no longer.
pub(super) fn waited_long_enough(c: &Ctx<'_>, waiting: &Waiting) -> Result<(), Refusal> {
    let needs = match row(c.name()).person.of(facts(c)) {
        Person::Never | Person::PersonIfAny => return Ok(()),
        Person::PersonOrDay => A_DAY,
        Person::PersonAndWait(wait) => wait,
        // How long somebody waits under a rule that can change is settled with the entry.
        Person::PersonAndWaitOfThePolicy | Person::ByTheOrder => return Ok(()),
    };
    let from = waiting.asked_at.checked_add(needs);
    if from.is_some_and(|from| from <= waiting.counts_from) {
        Ok(())
    } else {
        Err(Refusal::AssertionMissing)
    }
}

fn after(c: &Ctx<'_>, wait: Span) -> Result<When, Refusal> {
    c.now
        .checked_add(wait)
        .map(When::From)
        .ok_or(limit("the end of a wait"))
}

fn asks_for_everybody(c: &Ctx<'_>, counted: &[MemberId]) -> Result<(), Refusal> {
    match everybody_was_seen(c, counted) {
        Seen::ByThePerson => Ok(()),
        Seen::ByNobody => Err(Refusal::AssertionMissing),
    }
}

/// With a passkey when the signer has one in his list, at once in both cases.
///
/// In the first 24 hours after one was taken out without a passkey, a signer without one waits. Otherwise a
/// program would take out Anna's passkeys and let its own device in a second later.
fn if_any(c: &Ctx<'_>) -> Result<When, Refusal> {
    let Some(signer) = c.signer_member() else {
        // The first device of an account or of a member: nobody has a list yet.
        return Ok(When::AtOnce);
    };
    if c.has_person(&signer.id) {
        return Ok(When::AtOnce);
    }
    if !signer.passkeys.is_empty() {
        return Err(Refusal::AssertionMissing);
    }
    match signer.passkey_missed_until {
        Some(until) if c.now < until => after(c, A_DAY),
        Some(_) | None => Ok(When::AtOnce),
    }
}

/// `escrow_open`: after the wait that the rules of the person ask for, during which he and every admin can object.
/// Nobody waits for somebody who is removed already.
fn until_it_may_be_opened(c: &Ctx<'_>) -> Result<When, Refusal> {
    let about = whom_it_is_about(c.state, c.op).ok_or(Refusal::SubjectUnknown)?;
    match c.subject(&about)?.state {
        MemberState::Removed => Ok(When::AtOnce),
        MemberState::Invited
        | MemberState::Pending
        | MemberState::Active
        | MemberState::Suspended => {
            let rules = c.state.policy_for(&about, c.now);
            after(c, rules.escrow_open_wait)
        }
    }
}

/// A device or a set of ways: who signs decides how long it waits.
fn by_the_order(c: &Ctx<'_>, counted: &[MemberId]) -> Result<When, Refusal> {
    match c.op {
        Op::DeviceAdd { member, device, .. } => {
            let when = of_a_device(c, member, counted)?;
            waits_less_than_before(c, device, when, counted)?;
            Ok(when)
        }
        Op::RecoverySet { member, .. } => of_a_set(c, member, counted),
        Op::Genesis { .. }
        | Op::DeviceRemove { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::PasskeysSet { .. }
        | Op::Stop { .. }
        | Op::AccountDelete
        | Op::OrderCarry { .. } => Err(Refusal::Invalid(Invalid::StateDamaged(
            "the table asks for the order of section 7.5 where there is none",
        ))),
    }
}

fn of_a_device(c: &Ctx<'_>, member: &MemberId, counted: &[MemberId]) -> Result<When, Refusal> {
    match &c.who {
        Who::Recovery { way, .. } => after(c, wait_of(*way)),
        Who::Member { member: signer, .. } if signer.id == *member => if_any(c),
        Who::Member { .. } => match everybody_was_seen(c, counted) {
            Seen::ByThePerson => Ok(When::AtOnce),
            Seen::ByNobody => after(c, A_DAY),
        },
        Who::NewDevice { .. } | Who::Delegate(_) | Who::Payments => Err(c.no_role()),
    }
}

/// A device that waits already gets a second yes only from somebody who stands higher, and only when it is in
/// sooner with it.
///
/// Example: Anna's paper brings in her laptop, in 48 hours. An admin without a passkey says yes too, and that
/// would be 24 hours. But every device of Anna can stop an order without a passkey, also the phone that the thief
/// has. So the paper's order stays, and the admin uses his passkey.
///
/// A yes of the phone does not count either, although it would let the laptop in at once. The laptop would then be
/// one that the phone brought in, and a second later the phone would take it out, which it cannot do as long as
/// the laptop waits for the paper.
fn waits_less_than_before(
    c: &Ctx<'_>,
    device: &DeviceId,
    when: When,
    counted: &[MemberId],
) -> Result<(), Refusal> {
    let Some(there) = c.state.device(device) else {
        return Ok(());
    };
    let sooner = match (when, there.hold) {
        (When::AtOnce, _) => true,
        (When::From(new), Some(old)) => new < old,
        (When::From(_), None) => false,
    };
    let mine = standing_of_a_yes(c, &there.member, counted);
    if sooner && who_wins(mine, there.enrolled_by.standing()) == Wins::First {
        Ok(())
    } else {
        Err(Refusal::AnotherOneWaits)
    }
}

/// Where those stand who let a device of this member in.
pub(super) fn standing_of_a_yes(c: &Ctx<'_>, of: &MemberId, counted: &[MemberId]) -> Standing {
    match &c.who {
        Who::Recovery { way, .. } => Standing::of_way(*way),
        Who::Member { member, .. } if member.id == *of => Standing::OneDevice,
        Who::Member { .. } => match everybody_was_seen(c, counted) {
            Seen::ByThePerson => Standing::Above,
            Seen::ByNobody => Standing::NobodySeen,
        },
        // They let nobody in.
        Who::NewDevice { .. } | Who::Delegate(_) | Who::Payments => Standing::NobodySeen,
    }
}

/// When a set of ways counts: the shortest wait of those who signed it.
fn of_a_set(c: &Ctx<'_>, member: &MemberId, counted: &[MemberId]) -> Result<When, Refusal> {
    let subject = c.subject(member)?;
    if is_the_first_set(c, subject) || is_the_first_change_of_a_new_device(c, subject) {
        return Ok(When::AtOnce);
    }
    let mut wait = ONE_DEVICE_ALONE;
    for way in ways_beside(c) {
        wait = wait.min(wait_of(way));
    }
    if !counted.is_empty() {
        match above_were_seen(c, counted) {
            Seen::ByThePerson => return Ok(When::AtOnce),
            Seen::ByNobody => wait = wait.min(A_DAY),
        }
    }
    after(c, wait)
}

/// Whether the device came in the same change as this entry.
fn came_with_this_change(c: &Ctx<'_>, device: &Device) -> bool {
    let places = c.seq.get().saturating_sub(device.log_seq.get());
    let of_one_change =
        usize::try_from(places).is_ok_and(|places| places < MOST_ENTRIES_OF_A_CHANGE);
    device.added_at == c.now && of_one_change
}

/// The first set of a person comes with `genesis` or `member_join`.
fn is_the_first_set(c: &Ctx<'_>, subject: &Member) -> bool {
    subject.recovery.is_none() && is_of_a_newcomer(c)
}

/// Whether the signer is the first device of somebody who came to the account with this change.
fn is_of_a_newcomer(c: &Ctx<'_>) -> bool {
    let Who::Member { device, .. } = &c.who else {
        return false;
    };
    let is_first = match device.enrolled_by {
        EnrolledBy::Genesis | EnrolledBy::Invite => true,
        EnrolledBy::OwnDevice | EnrolledBy::Quorum | EnrolledBy::Recovery(_) => false,
    };
    is_first && came_with_this_change(c, device)
}

/// A device that a way back in or somebody above the person brought has had its wait. When the person lost her
/// other devices, the first change that it signs brings a new set of ways and her next key. Both count at once.
/// The set comes first in that change, because with the new key this right is over.
///
/// Her key has to be due since before the device came. Example: Anna's paper takes out all her devices and brings
/// in a laptop, and that laptop makes her a new paper at once. The other case: Anna has her phone, and an admin
/// brings in a laptop as her second device. Her key is not due. A thief who steals that laptop a year later makes
/// no new paper at once, not even when he takes the phone out first. In this case the old paper signs along.
fn is_the_first_change_of_a_new_device(c: &Ctx<'_>, subject: &Member) -> bool {
    let Who::Member { device, .. } = &c.who else {
        return false;
    };
    let was_helped_in = match device.enrolled_by {
        EnrolledBy::Recovery(_) | EnrolledBy::Quorum => true,
        EnrolledBy::Genesis | EnrolledBy::Invite | EnrolledBy::OwnDevice => false,
    };
    let is_newer_than_the_set = subject
        .recovery
        .as_ref()
        .is_none_or(|set| set.log_seq < device.log_seq);
    let was_due_before = match subject.key_stands {
        // The same place is possible: a change that waited counts from the next entry on, and that entry may be
        // the one that brings the device.
        KeyStands::Due { since } => since <= device.log_seq,
        KeyStands::InUse => false,
    };
    was_helped_in && is_newer_than_the_set && was_due_before
}

/// What the case says about the column `person`.
fn facts(c: &Ctx<'_>) -> PersonFacts {
    let role_of = |id: &MemberId| c.state.member(id).map(|member| member.role);
    let (had, gets) = match c.op {
        Op::MemberRole { member, role, .. } => (role_of(member), Some(*role)),
        Op::MemberSuspend { member } | Op::MemberRemove { member } => (role_of(member), None),
        // They change the role of nobody who is there.
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::DeviceRemove { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberResume { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::PasskeysSet { .. }
        | Op::RecoverySet { .. }
        | Op::Stop { .. }
        | Op::AccountDelete
        | Op::OrderCarry { .. } => (None, None),
    };
    PersonFacts {
        had,
        gets,
        gives: gives(c),
    }
}

/// Whether the order gives or loosens something. The table asks it only of the five orders that can do both; for
/// every other one the answer is the strict one.
fn gives(c: &Ctx<'_>) -> Gives {
    let takes = match c.op {
        Op::DeviceRemove { wipe, .. } => match wipe {
            Wipe::Keep => true,
            Wipe::Erase => false,
        },
        Op::GroupMove { group, new_parent } => {
            matches!(move_loosens(c, group, new_parent), Ok(None))
        }
        Op::PolicySet { scope, patch } => only_tightens(c, scope, patch),
        Op::Delegate { ops, .. } => ops.is_empty(),
        Op::PasskeysSet { member, passkeys } => {
            let listed = c.state.member(member).map(|found| &found.passkeys);
            let brings_none = passkeys
                .iter()
                .all(|(id, key)| listed.is_some_and(|listed| listed.get(id) == Some(key)));
            // The first list of a newcomer comes with him.
            brings_none || is_of_a_newcomer(c)
        }
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::RecoverySet { .. }
        | Op::Stop { .. }
        | Op::AccountDelete
        | Op::OrderCarry { .. } => false,
    };
    if takes {
        Gives::Takes
    } else {
        Gives::Gives
    }
}

/// Whether a change of the rules makes every one of them as strict as before or stricter.
fn only_tightens(c: &Ctx<'_>, scope: &PolicyScope, patch: &PolicyPatch) -> bool {
    let (before, after) = match scope {
        PolicyScope::Account => {
            let before = c.state.policy().clone();
            let after = apply_patch(&before, patch);
            (Some(before), Some(after))
        }
        PolicyScope::Group(group) => (
            c.state.effective_policy_of(group),
            c.state.effective_with_patch(group, patch),
        ),
    };
    match (before, after) {
        (Some(before), Some(after)) => check_tightens(&before, &after).is_ok(),
        (Some(_) | None, _) => false,
    }
}
