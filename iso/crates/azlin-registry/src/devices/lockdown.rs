//! "Lock down from this device" (planning/architecture.md section 2.5 verb `account_lockdown`; section 5.3
//! `reg_device`, `reg_family`, `reg_revocation`; section 5.13 events `revoked`; section 2.4 "a
//! stolen credential stops at revocation"; build unit S9, lane W1-S9c).
//!
//! The specification is the token server's `device_lockdown` (`azlin-token` `drives.rs`): every
//! other family revoked at once, the asking device keeps working. What changes (DRIFT D-7 of the
//! brief, answered for the wave by X-D-09 of ARCH29 9.13): the scope is the asking MEMBER (a person's
//! other devices, pending ones too), the asker's family is ROTATED under the same family id (its
//! credentials stay valid, section 5.11 names the family in a credential) instead of a new family,
//! the member's links are revoked through an `Effect`, and the old recovery-key branch with its
//! 48 h notice is the enrollment hold of section 7.5. The old rule F12 ("a pending recovery
//! survives a thief's device lockdown") is gone with it: a lockdown revokes pending devices too.

use azlin_regbase::{AccountId, DayStart, DeviceId, MemberId, TokenHash};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::events::Effect;
use crate::family::{self, Match};
use crate::rows::{DeviceState, FamilyRow, LogAction, LogActor, MemberState, RevokeReason};
use crate::store::{Change, RegistryRead};

use super::refusal::DeviceRefusal;
use super::revoke::{count_u16, device_revoked_events, log_change, revoke_device};
use super::{nothing, refused, DeviceOutcome, DeviceReply};

/// Every OTHER device of the member (active and pending) is revoked with its families, one
/// revocation row each, `revoked` events to the admins, the member's devices and each revoked
/// device, the member's links are revoked once through `Effect::RevokeLinksOfMember`, one log line
/// `lockdown` is written, and the asking device stays active with its live family rotated to
/// `new_hash` (generation + 1, same family id). Devices of other members and other accounts are not
/// touched.
///
/// Refused: `NoSuchDevice` (the asker has no row), `NotActive` (the asker is pending, revoked, of
/// another member or account, or its member is not active: a pending device must not lock down, that
/// would hand it the account at once), `NoSuchMember`. A lockdown with nothing left to revoke
/// changes nothing at all, the asker's family included (so it is idempotent). A failed read is an
/// error: it is never read as "no other devices".
///
/// Caller: `apply_device` (`DeviceCmd::Lockdown`, origin: a device credential).
pub(crate) fn lockdown(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    member: &MemberId,
    caller: &DeviceId,
    new_hash: &TokenHash,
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
    let mut touched = false;
    for row in view.devices_of_member(account, member)? {
        if row.device == *caller {
            continue;
        }
        let cut = revoke_device(
            view,
            &row,
            today,
            RevokeReason::Lockdown,
            None,
            &mut changes,
        )?;
        if cut.device {
            revoked += 1;
            events.extend(device_revoked_events(ctx, &row));
        }
        touched |= cut.any();
    }
    if !touched {
        return Ok(nothing(DeviceReply::LockedDown { revoked: 0 }));
    }
    let families = view.families_of_device(caller)?;
    let live: Vec<&FamilyRow> = families
        .iter()
        .filter(|candidate| candidate.revoked_at.is_none())
        .collect();
    match live.as_slice() {
        [] => {}
        [one] => match family::rotate(one, Match::Current, *new_hash, today) {
            Ok(rotated) => changes.push(Change::PutFamily(rotated)),
            Err(_) => {
                return Err(ApplyError::Invariant(Invariant::new(
                    "lockdown_family_rotation",
                )))
            }
        },
        _ => {
            return Err(ApplyError::Invariant(Invariant::new(
                "device_has_many_live_families",
            )))
        }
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
