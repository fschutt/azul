//! "Lock down from this device" (planning/architecture.md section 2.5 verb `account_lockdown`; section 5.3
//! `reg_device`, `reg_revocation`; section 5.13 events `revoked`; section 2.4 "a
//! stolen credential stops at revocation"; build unit S9, lane W1-S9c).
//!
//! Example: Anna's laptop is stolen. She presses the button on her phone. All her other devices are out at
//! once, the ones that still wait to be let in too, and none of them gets another credential. Her phone goes
//! on working: it keeps its key, and its credential stays good. The links that she has made stop working
//! (through an `Effect`).

use azlin_regbase::{AccountId, DayStart, DeviceId, MemberId};

use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::events::Effect;
use crate::rows::{DeviceState, LogAction, LogActor, MemberState, RevokeReason};
use crate::store::{Change, RegistryRead};

use super::refusal::DeviceRefusal;
use super::revoke::{count_u16, device_revoked_events, log_change, revoke_device, Cut};
use super::{nothing, refused, DeviceOutcome, DeviceReply};

/// Every OTHER device of the member (active and pending) is revoked, one
/// revocation row each, `revoked` events to the admins, the member's devices and each revoked
/// device, the member's links are revoked once through `Effect::RevokeLinksOfMember` and one log line
/// `lockdown` is written. The row of the asking device stays as it is. Devices of other members and
/// other accounts are not touched.
///
/// Refused: `NoSuchDevice` (the asker has no row), `NotActive` (the asker is pending, revoked, of
/// another member or account, or its member is not active: a pending device must not lock down, that
/// would hand it the account at once), `NoSuchMember`. A lockdown with nothing left to revoke
/// changes nothing at all (so it is idempotent). A failed read is an error: it is never read as "no
/// other devices".
///
/// Caller: `apply_device` (`DeviceCmd::Lockdown`, origin: a device credential).
pub(crate) fn lockdown(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    member: &MemberId,
    caller: &DeviceId,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(asker) = view.device(caller)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if asker.account != *account || asker.member != *member || asker.state != DeviceState::Active {
        return Ok(refused(DeviceRefusal::NotActive));
    }
    let Some(member_row) = view.member(account, member)? else {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    };
    if member_row.state != MemberState::Active {
        return Ok(refused(DeviceRefusal::NotActive));
    }
    let today = DayStart::of(ctx.now);
    let mut changes: Vec<Change> = Vec::new();
    let mut events = Vec::new();
    let mut revoked = 0usize;
    for row in view.devices_of_member(account, member)? {
        if row.device == *caller {
            continue;
        }
        match revoke_device(&row, today, RevokeReason::Lockdown, None, &mut changes) {
            Cut::Now => {
                revoked += 1;
                events.extend(device_revoked_events(ctx, &row));
            }
            Cut::Before => {}
        }
    }
    if revoked == 0 {
        return Ok(nothing(DeviceReply::LockedDown { revoked: 0 }));
    }
    changes.push(log_change(
        *account,
        today,
        LogAction::Lockdown,
        Some(LogActor::Device(*caller)),
        RevokeReason::Lockdown.as_str(),
    )?);
    Ok(Applied {
        changes,
        events,
        effects: vec![Effect::RevokeLinksOfMember {
            account: *account,
            member: *member,
        }],
        reply: DeviceOutcome::Done(DeviceReply::LockedDown {
            revoked: count_u16(revoked)?,
        }),
    })
}
