//! A new device says who it is, before anybody has let it in.
//!
//! Its row is `Pending`, and nobody hears of it: no event, no line in the log of the account. Somebody lets it in with an entry
//! of the team log, which names the same keys ([`crate::dispatch::team_log`]). From then on it signs in like any other device.
//!
//! The usual way needs no such row: Anna's phone reads the code on the screen of her laptop and signs the entry. Only who has no
//! device at hand asks here, and he is a stranger for the server. So he has to bring the word of somebody who knows him
//! ([`Vouched`]) before he takes a place. Else somebody who knows Anna's number could fill the places for her devices every day.

use azlin_regbase::{
    AccountId, DayStart, DeviceId, HardwareKey, LeaderTime, MemberId, MemberKind, SealedBlob,
    StrongColumns,
};

use azlin_policy::Policy;

use super::limits::{devices_cap, MAX_PENDING_PER_MEMBER, PENDING_BEGIN_TTL};
use super::refusal::DeviceRefusal;
use super::{refused, unchanged, DeviceOutcome};
use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::rows::{
    DeviceEvidence, DeviceRow, DeviceState, EnrolledBy, MemberState, RevocationSubject,
};
use crate::store::{Change, RegistryRead};

/// The public keys of a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceKeys {
    /// What is sealed to it, and what its signatures are checked with: a classical and a post-quantum key each.
    pub bundles: StrongColumns,
    /// The key in its security chip, when it has one. From the first proof on it signs with this one too.
    pub hardware: Option<HardwareKey>,
}

/// The sign-in of the company has said who sits at this device. Whoever has one has checked the signature, the time and the group of
/// that word.
///
/// **Nobody makes one today:** the word of the sign-in has no signed form yet, and until then the message for a new device is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vouched {
    account: AccountId,
    member: MemberId,
    device: DeviceId,
}

impl Vouched {
    /// The word for this person at this device.
    #[cfg(any(test, feature = "testkit"))]
    pub const fn for_tests(account: AccountId, member: MemberId, device: DeviceId) -> Vouched {
        Vouched {
            account,
            member,
            device,
        }
    }

    /// Whether the word is about what is asked here. Mallory works in the company too, and his word is a good one, for him.
    fn is_for(&self, cmd: &EnrollBegin) -> bool {
        self.account == cmd.account && self.member == cmd.member && self.device == cmd.device
    }
}

/// What a new device says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnrollBegin {
    pub account: AccountId,
    pub member: MemberId,
    /// The new device drew this number itself.
    pub device: DeviceId,
    pub keys: DeviceKeys,
    /// The name of the device, sealed to its owner.
    pub label_sealed: Option<SealedBlob>,
    pub evidence: Option<DeviceEvidence>,
}

/// How far a new device has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begun {
    /// Nobody has let it in yet.
    Waits,
    /// Somebody has, and its order in the team log counts from this time on.
    Held {
        /// The end of the waiting time.
        until: LeaderTime,
    },
    /// It is let in.
    Approved,
}

/// Whether nobody has let this device in for longer than [`PENDING_BEGIN_TTL`]. On the last day of that time it is not so yet.
pub(super) fn is_stale_begin(row: &DeviceRow, today: DayStart) -> bool {
    match (row.state, row.hold_until) {
        (DeviceState::Pending, None) => match row.last_seen.plus_days(PENDING_BEGIN_TTL) {
            Some(lapses) => lapses < today,
            None => false,
        },
        (DeviceState::Pending, Some(_))
        | (DeviceState::Active, Some(_) | None)
        | (DeviceState::Revoked, Some(_) | None) => false,
    }
}

/// How far the device of this row is, when it is not out.
fn begun(row: &DeviceRow) -> Option<Begun> {
    match (row.state, row.hold_until) {
        (DeviceState::Active, Some(_) | None) => Some(Begun::Approved),
        (DeviceState::Pending, Some(until)) => Some(Begun::Held { until }),
        (DeviceState::Pending, None) => Some(Begun::Waits),
        (DeviceState::Revoked, Some(_) | None) => None,
    }
}

/// Writes the row of a new device.
///
/// The same device may ask any number of times, and the answer says how far it is. *Example:* the answer to the first question
/// got lost on the train, and meanwhile Anna has let her laptop in with her phone. The laptop asks again, hears `Approved`, and
/// its row stays as it is.
///
/// A row is never written over: another device with the same number, a device of somebody else, and one that is out hear
/// `device_exists`.
///
/// How many devices may wait is counted without those that nobody has let in for some days, so an old attempt takes nobody's
/// place. How many a person may have at all say his rules, those of the account and of every group that he is in.
///
/// The word is asked before anything else, and also before the rows: a stranger does not hear whether there is such a person.
///
/// # Errors
/// The store did not answer.
///
/// Caller: the order `device_enroll_begin`, with the rules of [`crate::dispatch::team_log::member_policy`].
pub fn begin(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    vouched: &Vouched,
    rules: &Policy,
    cmd: &EnrollBegin,
) -> Result<Applied<DeviceOutcome<Begun>>, ApplyError> {
    if !vouched.is_for(cmd) {
        return Ok(refused(DeviceRefusal::NobodyVouches));
    }
    let EnrollBegin {
        account,
        member,
        device,
        keys,
        label_sealed,
        evidence,
    } = cmd;
    if view.account(account)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    }
    let Some(member_row) = view.member(account, member)? else {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    };
    if member_row.kind != MemberKind::Person {
        return Ok(refused(DeviceRefusal::NotAPerson));
    }
    if member_row.state != MemberState::Active {
        return Ok(refused(DeviceRefusal::MemberNotActive));
    }
    let person = RevocationSubject::Member(*account, *member);
    if view.revocation(&person)?.is_some() {
        return Ok(refused(DeviceRefusal::CredentialsRevoked));
    }
    if let Some(held) = view.device(device)? {
        let the_same = held.account == *account
            && held.member == *member
            && held.keys == keys.bundles
            && held.hardware == keys.hardware;
        return Ok(match (the_same, begun(&held)) {
            (true, Some(how_far)) => unchanged(how_far),
            (true, None) | (false, Some(_) | None) => refused(DeviceRefusal::DeviceExists),
        });
    }
    let today = DayStart::of(ctx.now);
    let mut live = 0usize;
    let mut waiting = 0usize;
    for row in view.devices_of_member(account, member)? {
        match row.state {
            DeviceState::Active => live += 1,
            DeviceState::Pending => {
                if !is_stale_begin(&row, today) {
                    live += 1;
                    waiting += 1;
                }
            }
            DeviceState::Revoked => {}
        }
    }
    if live >= usize::from(devices_cap(rules)) {
        return Ok(refused(DeviceRefusal::DevicesFull));
    }
    if waiting >= usize::from(MAX_PENDING_PER_MEMBER) {
        return Ok(refused(DeviceRefusal::TooManyPending));
    }
    let row = DeviceRow {
        device: *device,
        account: *account,
        member: *member,
        keys: keys.bundles.clone(),
        hardware: keys.hardware,
        state: DeviceState::Pending,
        // The entry that lets it in writes how it was. Until then the strictest way stands here.
        enrolled_by: EnrolledBy::Quorum,
        hold_until: None,
        evidence: *evidence,
        label_sealed: label_sealed.clone(),
        push_sealed: None,
        p2p_id: None,
        wipe_requested_at: None,
        last_seen: today,
        last_given: None,
        twice_on: None,
        added_seq: 0,
        removed_seq: None,
    };
    Ok(Applied {
        changes: vec![Change::PutDevice(row)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: DeviceOutcome::Done(Begun::Waits),
    })
}
