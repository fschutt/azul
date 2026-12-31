//! The orders about somebody's own devices, passkeys and ways back in, and the two that end something: `stop`
//! and `account_delete` (planning/architecture.md section 7.5).
//!
//! `order.rs` says who stands above whom and how long each of them waits. Here stands what each order asks for
//! before that question comes up.

use std::collections::BTreeMap;

use azlin_policy::DeviceApproval;
use azlin_regbase::{PasskeyId, Place};
use azlin_seams::Epoch;

use super::*;
use crate::devices::{EnrolledBy, PublicKeys};
use crate::ops::{NextMemberKeys, WayKeys, Which, MOST_PASSKEYS};
use crate::order::{standing_of, who_wins, Standing, Wins};
use crate::passkeys::PasskeyKey;

/// The most devices of one person that may wait because a way back in brought them. The policy's number of
/// devices does not count for these: a thief who has filled it must not keep Anna's paper out.
const MOST_WAITING_BY_WAYS: usize = 4;

/// The most keys that one person may refuse for new devices (est.).
const MOST_REFUSED: usize = 256;

/// Who gives an order about somebody's devices.
enum By<'a> {
    /// This device of the person.
    OwnDevice(&'a Device),
    /// The person, with a way back in.
    Way(Way),
    /// Somebody else who has a role above the person.
    Above(&'a Member),
}

/// Who signed, for an order about the devices of `subject`. A way back in is good for its own person only.
fn who_acts<'a>(c: &Ctx<'a>, op: OpName, subject: &MemberId) -> Result<By<'a>, Refusal> {
    if let Who::Recovery { member, way } = &c.who {
        return if member.id == *subject {
            Ok(By::Way(*way))
        } else {
            Err(c.no_role())
        };
    }
    let gate = gate(c, row(op), Some(subject))?;
    match (gate, &c.who) {
        (Gate::Own, Who::Member { device, .. }) => Ok(By::OwnDevice(*device)),
        (Gate::Role(_), Who::Member { member, .. }) => Ok(By::Above(*member)),
        (Gate::Own | Gate::Role(_) | Gate::ByGroupRole | Gate::Delegate, _) => Err(c.no_role()),
    }
}

/// `device_add` | an own device; a second owner, or for somebody who is no owner an admin, as many as the rule
/// asks for; the person's paper; two contacts | the member is Active; the id and the keys are new, or the
/// device waits with the same keys and somebody higher says yes to it; nobody refused the key who stands as
/// high | QuorumEnrollment for the owners and admins, and only where `device_approval` is `self or quorum`.
///
/// How long the device waits is the question of `person::when`.
pub(super) fn device_add(
    c: &Ctx<'_>,
    member: &MemberId,
    device: &DeviceId,
    keys: &PublicKeys,
) -> Result<Vec<MemberId>, Refusal> {
    let by = who_acts(c, OpName::DeviceAdd, member)?;
    let subject = c.subject(member)?;
    if subject.state != MemberState::Active {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    is_new_or_waits(c, member, device, keys)?;
    let counted = match &by {
        By::OwnDevice(_) | By::Way(_) => Vec::new(),
        By::Above(signer) => lets_in_from_above(c, signer, subject)?,
    };
    let stands = person::standing_of_a_yes(c, member, &counted);
    not_refused(c, subject, keys, stands)?;
    room_for_a_device(c, member, device, &by)?;
    Ok(counted)
}

/// The id of a device is never used twice, and neither is one of its keys. The one case in which the id may be
/// there already: this device waits, and now somebody who stands higher lets it in.
///
/// Example: Anna comes back with her paper, and her new laptop would wait for 48 hours. A second owner says yes
/// to the same laptop, with his passkey, and it is in at once.
fn is_new_or_waits(
    c: &Ctx<'_>,
    member: &MemberId,
    device: &DeviceId,
    keys: &PublicKeys,
) -> Result<(), Refusal> {
    if let Some(there) = c.state.device(device) {
        let waits = match there.state {
            DeviceState::Pending { hold_until } => c.now < hold_until,
            DeviceState::Active | DeviceState::Revoked => false,
        };
        if !waits || there.member != *member || there.keys != *keys {
            return Err(Refusal::Invalid(Invalid::IdTaken));
        }
    }
    let same_key = c.state.devices().any(|other| {
        other.id != *device
            && (other.keys.signer_id() == keys.signer_id()
                || other.keys.has_the_same_seal_key(keys))
    });
    if same_key {
        return Err(args("another device of the account has one of these keys"));
    }
    Ok(())
}

/// Whether a second owner, or an admin for somebody who is no owner, may bring in a device: as many different
/// people as the rule asks for, each of them for 7 days in the role.
fn lets_in_from_above(
    c: &Ctx<'_>,
    signer: &Member,
    subject: &Member,
) -> Result<Vec<MemberId>, Refusal> {
    match c.state.policy_for(&subject.id, c.now).device_approval {
        DeviceApproval::SelfOrQuorum => {}
        DeviceApproval::SelfOnly => {
            return Err(Refusal::PolicyForbids(PolicyReason::DeviceApprovalSelfOnly));
        }
    }
    stands_above(c, signer, subject)?;
    require(c, row(OpName::DeviceAdd), QuorumFacts::default())
}

/// The signer has a role above the member, and has it for long enough.
fn stands_above(c: &Ctx<'_>, signer: &Member, subject: &Member) -> Result<(), Refusal> {
    if !may_touch(c, subject.role) {
        return Err(c.no_role());
    }
    if !counts_in_the_order(signer, subject.role, c.now) {
        return Err(too_new(signer, subject.role));
    }
    Ok(())
}

/// Nobody refused this key who stands as high as the one who lets it in now, or higher. Whoever has no say about
/// the devices of the person cannot refuse one either.
fn not_refused(
    c: &Ctx<'_>,
    subject: &Member,
    keys: &PublicKeys,
    stands: Standing,
) -> Result<(), Refusal> {
    for refusal in c.state.refusals_of(&keys.signer_id()) {
        let refused_by = if refusal.by == subject.id {
            Standing::OneDevice
        } else {
            let above = c.state.member(&refusal.by).is_some_and(|other| {
                has_the_role_above(other, subject)
                    && counts_in_the_order(other, subject.role, c.now)
            });
            if !above {
                continue;
            }
            Standing::Above
        };
        match who_wins(stands, refused_by) {
            Wins::First => {}
            Wins::Second | Wins::Neither => return Err(Refusal::KeyRefused),
        }
    }
    Ok(())
}

fn room_for_a_device(
    c: &Ctx<'_>,
    member: &MemberId,
    device: &DeviceId,
    by: &By<'_>,
) -> Result<(), Refusal> {
    if c.state.device(device).is_none() && c.state.devices().count() >= MAX_DEVICES {
        return Err(limit("devices"));
    }
    let others = c.state.devices_of(member).filter(|other| {
        let is_out = match other.state {
            DeviceState::Revoked => true,
            DeviceState::Active | DeviceState::Pending { .. } => false,
        };
        other.id != *device && !is_out
    });
    match by {
        By::Way(_) => {
            let waiting = others.filter(|other| {
                let by_a_way = matches!(other.enrolled_by, EnrolledBy::Recovery(_));
                by_a_way && !other.state.is_active_at(c.now)
            });
            if waiting.count() >= MOST_WAITING_BY_WAYS {
                return Err(limit("devices that wait for one person"));
            }
        }
        By::OwnDevice(_) | By::Above(_) => {
            let max = c.state.policy_for(member, c.now).max_devices_per_member;
            if others.count() >= usize::from(max) {
                return Err(Refusal::PolicyForbids(PolicyReason::MaxDevices { max }));
            }
        }
    }
    Ok(())
}

/// Whether a device whose wait is over is still let in: it waits, its member is there, and for an owner or an
/// admin who brings it in his row of the table still holds.
pub(super) fn still_lets_in(
    c: &Ctx<'_>,
    member: &MemberId,
    device: &DeviceId,
) -> Result<Vec<MemberId>, Refusal> {
    let by = who_acts(c, OpName::DeviceAdd, member)?;
    let subject = c.subject(member)?;
    if subject.state != MemberState::Active {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    let found = c.state.device(device).ok_or(Refusal::SubjectUnknown)?;
    match found.state {
        DeviceState::Pending { .. } => {}
        DeviceState::Active | DeviceState::Revoked => {
            return Err(Refusal::Invalid(Invalid::StateDamaged(
                "an order waits for a device that does not",
            )));
        }
    }
    match by {
        By::OwnDevice(_) | By::Way(_) => Ok(Vec::new()),
        By::Above(signer) => lets_in_from_above(c, signer, subject),
    }
}

/// `device_remove` | an own device; whoever stands above the member; the person's paper; two contacts | a device
/// is there that the signer may take out, and somebody can come back in | AdminChange when the member is an owner
/// or admin, and as many as for letting a device in when one goes that still waits.
///
/// Example: Anna presses "lock everything else" on her laptop. That is `AllBut`, and the laptop has to be one of
/// her devices: otherwise all of them would be out.
pub(super) fn device_remove(c: &Ctx<'_>, which: &Which) -> Result<Vec<MemberId>, Refusal> {
    let member = whom_it_is_about(c.state, c.op).ok_or(Refusal::SubjectUnknown)?;
    let by = who_acts(c, OpName::DeviceRemove, &member)?;
    let subject = c.subject(&member)?;
    stays_is_there(c, which)?;
    if let By::Above(signer) = &by {
        stands_above(c, signer, subject)?;
    }
    let hit = c.state.devices_hit_by(which, &c.actor(), c.now);
    if hit.is_empty() {
        return Err(no_device_goes(c, which));
    }
    match &by {
        By::OwnDevice(signer) => {
            let another = c
                .state
                .devices_of(&member)
                .any(|other| !hit.contains(&other.id) && other.state.is_active_at(c.now));
            if hit.contains(&signer.id) && !another && subject.recovery.is_none() {
                return Err(Refusal::LastDevice);
            }
            Ok(Vec::new())
        }
        By::Way(_) => Ok(Vec::new()),
        By::Above(_) => {
            let one_waits = hit.iter().any(|id| {
                c.state
                    .device(id)
                    .is_some_and(|device| !device.state.is_active_at(c.now))
            });
            if one_waits {
                return require(c, row(OpName::DeviceAdd), QuorumFacts::default());
            }
            let facts = QuorumFacts {
                subject_is_admin_class: is_admin_class(subject.role),
                ..QuorumFacts::default()
            };
            require(c, row(OpName::DeviceRemove), facts)
        }
    }
}

/// Whether devices that are out still delete their files when the wait for that is over. Whoever takes out his own
/// devices needs no more: an order that a stolen phone gave alone ended when the phone was taken out. Somebody else
/// has to stand above the person still, and as many people as for the removal.
///
/// Example: an admin without a passkey takes out Bob's laptop and tells it to delete everything. The next day he is
/// thrown out himself, because his computer was hacked. Bob's laptop stays out, and its files stay.
pub(super) fn still_erases<'a>(
    state: &'a TeamState,
    waiting: &'a Waiting,
    again: impl FnOnce(Who<'a>) -> Ctx<'a>,
) -> Result<Vec<MemberId>, Refusal> {
    let about = whom_it_is_about(state, &waiting.order).ok_or(Refusal::SubjectUnknown)?;
    if waiting.by.member() == Some(about) {
        return Ok(Vec::new());
    }
    let c = again(signer_again(state, waiting, waiting.counts_from)?);
    let By::Above(signer) = who_acts(&c, OpName::DeviceRemove, &about)? else {
        return Err(c.no_role());
    };
    let subject = c.subject(&about)?;
    stands_above(&c, signer, subject)?;
    let facts = QuorumFacts {
        subject_is_admin_class: is_admin_class(subject.role),
        ..QuorumFacts::default()
    };
    require(&c, row(OpName::DeviceRemove), facts)
}

/// The device that stays is a device of this member, and it is not out.
fn stays_is_there(c: &Ctx<'_>, which: &Which) -> Result<(), Refusal> {
    let Which::AllBut { member, device } = which else {
        return Ok(());
    };
    let is_there = c.state.device(device).is_some_and(|stays| {
        let is_out = match stays.state {
            DeviceState::Revoked => true,
            DeviceState::Active | DeviceState::Pending { .. } => false,
        };
        stays.member == *member && !is_out
    });
    if is_there {
        Ok(())
    } else {
        Err(args("the device that stays is no device of this member"))
    }
}

/// Why a `device_remove` takes out no device at all.
fn no_device_goes(c: &Ctx<'_>, which: &Which) -> Refusal {
    match which {
        Which::One { device } => match c.state.device(device).map(|found| found.state) {
            None => Refusal::SubjectUnknown,
            Some(DeviceState::Revoked) => Refusal::Invalid(Invalid::DeviceRevoked),
            // It waits, and those who bring it in stand higher than the signer.
            Some(DeviceState::Pending { .. } | DeviceState::Active) => c.no_role(),
        },
        Which::AllBut { .. } | Which::All { .. } => {
            args("no device of this member is left to take out")
        }
    }
}

/// `device_refuse` | every device of a member | the device and its key are not in the log | none.
///
/// The entry does not say whose device it would be: the key asked, and nobody let it in. `device_add` asks later
/// whether the one who refused has a say.
pub(super) fn device_refuse(
    c: &Ctx<'_>,
    device: &DeviceId,
    key: &SignerId,
) -> Result<Vec<MemberId>, Refusal> {
    let signer = c.signer_member().ok_or_else(|| c.no_role())?;
    gate(c, row(OpName::DeviceRefuse), Some(&signer.id))?;
    let is_there = c
        .state
        .devices()
        .any(|other| other.id == *device || other.keys.signer_id() == *key);
    if is_there {
        return Err(args(
            "this device is in the log, so it is taken out and not refused",
        ));
    }
    if c.state
        .refusals_of(key)
        .any(|refusal| refusal.by == signer.id)
    {
        return Err(args("the signer has refused this key before"));
    }
    if c.state.refusals_by(&signer.id).count() >= MOST_REFUSED {
        return Err(limit("keys that one person refused"));
    }
    Ok(Vec::new())
}

/// `member_rekey` | an own device | the next number, and other keys than now | none.
pub(super) fn member_rekey(
    c: &Ctx<'_>,
    member: &MemberId,
    keys: &NextMemberKeys,
) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::MemberRekey), Some(member))?;
    c.state
        .check_next_member_keys(member, keys)
        .map_err(|why| args(why.words()))?;
    Ok(Vec::new())
}

/// The own order of a person about something that an app does not have.
fn own_order_of_a_person<'a>(c: &Ctx<'a>, member: &MemberId) -> Result<&'a Member, Refusal> {
    gate(c, row(c.name()), Some(member))?;
    let subject = c.subject(member)?;
    match subject.kind {
        MemberKind::Person => Ok(subject),
        MemberKind::App => Err(args("an app has no passkeys and no way back in")),
    }
}

/// `passkeys_set` | an own device | the whole list, at most 16 | none.
pub(super) fn passkeys_set(
    c: &Ctx<'_>,
    member: &MemberId,
    passkeys: &BTreeMap<PasskeyId, PasskeyKey>,
) -> Result<Vec<MemberId>, Refusal> {
    own_order_of_a_person(c, member)?;
    if passkeys.len() > MOST_PASSKEYS {
        return Err(limit("passkeys of one person"));
    }
    Ok(Vec::new())
}

/// `recovery_set` | an own device, and whoever signs along decides how long it waits | at least one way; each is
/// exactly the one of the set before, or it has keys that no other way has and none of the set before had; one is new
/// or gone; the next number; no set waits that somebody higher asked for | none.
///
/// The members it returns are those above the person whose signatures are enough together. When they are not
/// enough, the set is not refused: it waits as long as one that nobody signed along.
pub(super) fn recovery_set(
    c: &Ctx<'_>,
    member: &MemberId,
    number: Epoch,
    ways: &BTreeMap<Way, WayKeys>,
) -> Result<Vec<MemberId>, Refusal> {
    let subject = own_order_of_a_person(c, member)?;
    if ways.is_empty() {
        return Err(args("a set of ways back in has at least one"));
    }
    let now = subject.recovery.as_ref().map(|set| &set.ways);
    if now == Some(ways) {
        return Err(args("this is the set of ways that counts already"));
    }
    let mut seen: Vec<&WayKeys> = now.into_iter().flat_map(BTreeMap::values).collect();
    for (way, keys) in ways {
        // It stays as it is. Example: Anna makes a new paper, and the cards of her two contacts go on working.
        if now.is_some_and(|now| now.get(way) == Some(keys)) {
            continue;
        }
        let twice = seen
            .iter()
            .any(|other| other.sign.id() == keys.sign.id() || other.seal == keys.seal);
        if twice {
            return Err(args("another way back in has this key"));
        }
        seen.push(keys);
    }
    if !is_next_set(subject, number) {
        return Err(args(
            "the number of a set of ways is one more than the one before",
        ));
    }
    let counted = person::enough_above(c);
    let mine = person::standing_of_the_set(c, &counted);
    for waiting in c.state.waiting() {
        let of_the_same = matches!(
            &waiting.order,
            Op::RecoverySet { member: other, .. } if other == member
        );
        if !of_the_same {
            continue;
        }
        match who_wins(mine, waiting.standing()) {
            Wins::First => {}
            Wins::Neither if waiting.by == c.actor() => {}
            Wins::Neither | Wins::Second => return Err(Refusal::AnotherOneWaits),
        }
    }
    Ok(counted)
}

fn is_next_set(subject: &Member, number: Epoch) -> bool {
    match &subject.recovery {
        Some(set) => set.number.next() == Some(number),
        None => number == Epoch::FIRST,
    }
}

/// Whether a set of ways whose wait is over still counts: the member is there, no other set came in between, and
/// everybody still holds whose signature made the wait shorter. A set that a device began alone needs its device.
pub(super) fn set_is_still_allowed(
    state: &TeamState,
    waiting: &Waiting,
    member: &MemberId,
    number: Epoch,
) -> Result<Vec<MemberId>, Refusal> {
    let subject = state.member(member).ok_or(Refusal::SubjectUnknown)?;
    if subject.state != MemberState::Active {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !is_next_set(subject, number) {
        return Err(args("another set of ways came in between"));
    }
    if waiting.began_alone() {
        signer_again(state, waiting, waiting.counts_from)?;
        return Ok(Vec::new());
    }
    let mut people = false;
    for helper in &waiting.helpers {
        match helper {
            CosignedBy::Device { .. } => people = true,
            CosignedBy::Recovery { way, .. } => {
                let is_open = subject
                    .recovery
                    .as_ref()
                    .is_some_and(|set| set.ways.contains_key(way));
                if !is_open {
                    return Err(Refusal::SignerUnknown);
                }
            }
        }
    }
    if !people {
        return Ok(Vec::new());
    }
    let (device, of) = match &waiting.by {
        Actor::Device { device, member } => (*device, *member),
        Actor::Recovery { .. } | Actor::Delegate(_) | Actor::Payments => {
            return Err(Refusal::Invalid(Invalid::StateDamaged(
                "a set of ways that no device signed",
            )));
        }
    };
    let persons = BTreeSet::new();
    let c = Ctx {
        state,
        now: waiting.counts_from,
        account: state.account(),
        seq: waiting.place.seq,
        op: &waiting.order,
        names: None,
        cosigners: &waiting.helpers,
        persons: &persons,
        // The device may be out since then. The people above answer for the set.
        who: Who::NewDevice { device, member: of },
    };
    let counted = person::enough_above(&c);
    if counted.is_empty() {
        return Err(Refusal::QuorumShort {
            have: 0,
            need: needed(&c).get(),
        });
    }
    Ok(counted)
}

/// `stop` | for a device or a set of ways whoever stands higher than those who asked for it; for the removal of
/// an owner he himself; for the deletion of the account one owner, one admin, or the paper of one; for everything
/// else the person who asked for it, the person whom it is about, and every owner and admin | the order waits.
pub(super) fn stop(c: &Ctx<'_>, entry: &Place) -> Result<Vec<MemberId>, Refusal> {
    let waiting = c
        .state
        .waiting
        .get(&entry.seq)
        .filter(|waiting| waiting.place == *entry)
        .ok_or(Refusal::SubjectUnknown)?;
    let about = whom_it_is_about(c.state, &waiting.order);
    let asked_for_it = waiting.by.member().is_some() && waiting.by.member() == c.actor().member();
    let about_an_owner = about
        .and_then(|id| c.state.member(&id))
        .is_some_and(|subject| subject.role == Role::Owner);
    let may = match &waiting.order {
        Op::DeviceAdd { member, .. } | Op::RecoverySet { member, .. } => {
            return stop_of_a_way_in(c, waiting, member);
        }
        Op::MemberRemove { .. } | Op::MemberSuspend { .. } | Op::MemberRole { .. }
            if about_an_owner =>
        {
            (asked_for_it && c.signer_member().is_some()) || signs_for_himself(c, about.as_ref())
        }
        Op::AccountDelete => {
            let signer = c.actor().member().and_then(|id| c.state.member(&id));
            let is_admin = signer.is_some_and(|signer| is_admin_class(signer.role));
            is_admin && signs_for_himself(c, signer.map(|signer| &signer.id))
        }
        // The devices are out already, and only the erasing of their files waits. Whoever has lost all of them says no with
        // a way back in.
        Op::DeviceRemove { .. } => {
            with_a_device(c, asked_for_it, about) || with_his_way_back(c, waiting, about)
        }
        Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::PasskeysSet { .. } => with_a_device(c, asked_for_it, about),
        // They never wait. When one of them ever does, somebody has to say here who ends it.
        Op::Genesis { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::GroupRekey { .. }
        | Op::AuditKeySet { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRekey { .. }
        | Op::Stop { .. }
        // What waits is the order in it.
        | Op::OrderCarry { .. } => false,
    };
    if may {
        Ok(Vec::new())
    } else {
        Err(c.no_role())
    }
}

/// Whether a device signs, of the person who asked for it, of the one whom it is about, or of an owner or an admin.
fn with_a_device(c: &Ctx<'_>, asked_for_it: bool, about: Option<MemberId>) -> bool {
    c.signer_member().is_some_and(|signer| {
        asked_for_it || is_admin_class(signer.role) || Some(signer.id) == about
    })
}

/// Whether the person whom it is about signs with a way back in that stands as high as those who asked, or higher.
///
/// Example: two contacts take all of Anna's devices out and order them to erase their files. She has only her paper left,
/// and it stands above the contacts. When a copy of that very paper gave the order, the paper still ends it: the devices
/// stay out, and only the files stay with it.
fn with_his_way_back(c: &Ctx<'_>, waiting: &Waiting, about: Option<MemberId>) -> bool {
    match &c.who {
        Who::Recovery { member, way } => {
            let wins = who_wins(Standing::of_way(*way), waiting.standing());
            Some(member.id) == about && matches!(wins, Wins::First | Wins::Neither)
        }
        Who::Member { .. } | Who::NewDevice { .. } | Who::Delegate(_) | Who::Payments => false,
    }
}

/// Whether a stop bars the ways back in that signed the order which it ends: it comes from somebody who stands higher
/// than they do, with everybody whom that takes.
///
/// Example: a thief has a copy of Anna's paper, takes her devices out and orders them to erase their files. One admin alone
/// ends the erasing, and so does Anna. When Bob and Carl, both owners, sign the stop together, the paper is barred too.
pub(super) fn bars(c: &Ctx<'_>) -> Bars {
    let Op::Stop { entry } = c.op else {
        return Bars::NoWay;
    };
    let Some(waiting) = c.state.waiting.get(&entry.seq) else {
        return Bars::NoWay;
    };
    let about = whom_it_is_about(c.state, &waiting.order);
    let Some(subject) = about.and_then(|id| c.state.member(&id)) else {
        return Bars::NoWay;
    };
    let stands_higher = match (standing_of(&c.actor(), &subject.id), c.signer_member()) {
        (Some(Standing::Above), Some(signer)) => {
            has_the_role_above(signer, subject)
                && stands_above(c, signer, subject).is_ok()
                && quorum(c, QuorumClass::QuorumEnrollment).is_ok()
        }
        (Some(Standing::Above), None) | (None, _) => false,
        (
            Some(
                mine @ (Standing::NobodySeen
                | Standing::OneDevice
                | Standing::TwoContacts
                | Standing::PaperCode),
            ),
            _,
        ) => who_wins(mine, waiting.standing()) == Wins::First,
    };
    if stands_higher {
        Bars::TheWays
    } else {
        Bars::NoWay
    }
}

/// Whether this person signed himself: with a device, or with the code on his paper.
fn signs_for_himself(c: &Ctx<'_>, person: Option<&MemberId>) -> bool {
    match &c.who {
        Who::Member { member, .. } => Some(&member.id) == person,
        Who::Recovery {
            member,
            way: Way::Code,
        } => Some(&member.id) == person,
        Who::Recovery {
            way: Way::Contacts, ..
        }
        | Who::NewDevice { .. }
        | Who::Delegate(_)
        | Who::Payments => false,
    }
}

/// Whether the signer may end the wait of a device or of a set of ways: he stands higher than those who asked.
///
/// The 24 hours of an order that came without a passkey are the exception. Every owner and every admin alone
/// ends such an order, and so does everybody below them.
fn stop_of_a_way_in(
    c: &Ctx<'_>,
    waiting: &Waiting,
    member: &MemberId,
) -> Result<Vec<MemberId>, Refusal> {
    let subject = c.subject(member)?;
    let theirs = waiting.standing();
    let (mine, counted) = match (&c.who, standing_of(&c.actor(), member)) {
        (Who::Member { member: signer, .. }, Some(Standing::Above)) => {
            if !has_the_role_above(signer, subject) && !is_admin_class(signer.role) {
                return Err(c.no_role());
            }
            match theirs {
                Standing::NobodySeen => (Standing::Above, Vec::new()),
                Standing::OneDevice
                | Standing::TwoContacts
                | Standing::PaperCode
                | Standing::Above => {
                    stands_above(c, signer, subject)?;
                    let counted = quorum(c, QuorumClass::QuorumEnrollment)?;
                    (Standing::Above, counted)
                }
            }
        }
        (_, Some(stands)) => (stands, Vec::new()),
        (_, None) => return Err(c.no_role()),
    };
    match who_wins(mine, theirs) {
        Wins::First => Ok(counted),
        Wins::Second | Wins::Neither => Err(c.no_role()),
    }
}

/// `account_delete` | admin | no other one waits | AdminChange. Each of them needs a passkey, and it waits for 14
/// days.
pub(super) fn account_delete(c: &Ctx<'_>) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::AccountDelete), None)?;
    let another = c
        .state
        .waiting()
        .any(|waiting| matches!(waiting.order, Op::AccountDelete));
    if another {
        return Err(Refusal::AnotherOneWaits);
    }
    require(c, row(OpName::AccountDelete), QuorumFacts::default())
}
