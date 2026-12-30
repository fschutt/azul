//! A device or a person is taken out: the rows, the line in the log of the account, and who hears of it.
//!
//! The one step is [`revoke_device`]: the row of the device says that it is out, and a revocation row records why. The nodes refuse
//! the credentials of a device with such a row, and at the next refresh the row of the device is looked at, so its key is worth
//! nothing from this entry on.

use azlin_regbase::{AccountId, DayStart, MemberId, SmallText};

use super::refusal::DeviceRefusal;
use super::{refused, unchanged, DeviceOutcome};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::events::{Audience, DerivedEvent, Effect, EventKind, EventSubject};
use crate::rows::{
    DeviceRow, DeviceState, LogAction, LogActor, LogLine, RevocationRow, RevocationSubject,
    RevokeReason,
};
use crate::store::{Change, RegistryRead};

/// One line of the log of the account. The `detail` is the word of a way in or of a reason, and never free text.
///
/// Caller: `revoke_member`, the team log.
pub(crate) fn log_change(
    account: AccountId,
    today: DayStart,
    action: LogAction,
    by: Option<LogActor>,
    detail: &'static str,
) -> Result<Change, ApplyError> {
    let detail = SmallText::new(detail)
        .map_err(|_| ApplyError::Invariant(Invariant::new("devices_word_too_long")))?;
    Ok(Change::AppendLog(LogLine {
        account,
        at: today,
        action,
        by,
        detail,
    }))
}

/// The device itself hears that it is out, whatever its state is.
///
/// Caller: `device_revoked_events`, `revoke_member`, the team log.
pub(crate) fn device_event(ctx: &ApplyCtx, row: &DeviceRow) -> DerivedEvent {
    DerivedEvent {
        kind: EventKind::Revoked,
        account: row.account,
        subject: EventSubject::Device(row.device),
        audience: Audience::Device(row.device),
        index: ctx.index,
    }
}

/// The admins, the other devices of the person and the device itself hear that it is out.
///
/// Caller: the team log.
pub(crate) fn device_revoked_events(ctx: &ApplyCtx, row: &DeviceRow) -> [DerivedEvent; 2] {
    [
        DerivedEvent {
            kind: EventKind::Revoked,
            account: row.account,
            subject: EventSubject::Device(row.device),
            audience: Audience::AdminsAndMemberDevices(row.member),
            index: ctx.index,
        },
        device_event(ctx, row),
    ]
}

/// When a device was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cut {
    /// By this call: the changes hold its row and the revocation row.
    Now,
    /// Before it. The call changes nothing.
    Before,
}

/// Takes one device out: its row and a revocation row that records why. A device that is out already keeps both, so the first
/// reason stays.
///
/// Caller: `revoke_member`, `sweep_begins`, the team log.
pub(crate) fn revoke_device(
    row: &DeviceRow,
    today: DayStart,
    why: RevokeReason,
    removed_seq: Option<u64>,
    changes: &mut Vec<Change>,
) -> Cut {
    match row.state {
        DeviceState::Revoked => return Cut::Before,
        DeviceState::Pending | DeviceState::Active => {}
    }
    changes.push(Change::PutDevice(DeviceRow {
        state: DeviceState::Revoked,
        removed_seq,
        ..row.clone()
    }));
    changes.push(Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Device(row.device),
        at: today,
        reason: why,
        prune_after: None,
    }));
    Cut::Now
}

/// Takes a person out: all devices, also those that still wait, and the links that he made. The reply says how many devices went
/// out now. The row of the member is written by the team log. A second call changes nothing.
///
/// *Example:* Bob leaves the company. His phone and his laptop are out, the new tablet that nobody has let in yet too, and the
/// links that he sent to customers open nothing any more.
///
/// # Errors
/// The store did not answer.
///
/// Caller: the team log.
pub(crate) fn revoke_member(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    member: &MemberId,
    reason: RevokeReason,
) -> Result<Applied<DeviceOutcome<usize>>, ApplyError> {
    if view.account(account)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    }
    if view.member(account, member)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    }
    let today = DayStart::of(ctx.now);
    let mut changes = Vec::new();
    let mut events = Vec::new();
    let mut out = 0usize;
    for row in view.devices_of_member(account, member)? {
        match revoke_device(&row, today, reason, None, &mut changes) {
            Cut::Now => {
                out += 1;
                events.push(device_event(ctx, &row));
            }
            Cut::Before => {}
        }
    }
    let subject = RevocationSubject::Member(*account, *member);
    let first = view.revocation(&subject)?.is_none();
    if first {
        changes.push(Change::PutRevocation(RevocationRow {
            subject,
            at: today,
            reason,
            prune_after: None,
        }));
        changes.push(log_change(
            *account,
            today,
            LogAction::MemberRemove,
            None,
            reason.as_str(),
        )?);
        events.push(DerivedEvent {
            kind: EventKind::Revoked,
            account: *account,
            subject: EventSubject::Member(*member),
            audience: Audience::AccountAdmins,
            index: ctx.index,
        });
    }
    if !first && out == 0 {
        return Ok(unchanged(0));
    }
    Ok(Applied {
        changes,
        events,
        effects: vec![Effect::RevokeLinksOfMember {
            account: *account,
            member: *member,
        }],
        reply: DeviceOutcome::Done(out),
    })
}
