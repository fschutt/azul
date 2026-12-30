//! Revocation and the small commands of a device (planning/architecture.md section 5.3
//! `reg_revocation` and `reg_device` columns `wipe_requested_at`, `push_sealed`, `p2p_id`; section
//! 5.9 `device_remove`; section 5.13 events `revoked` and `wipe_requested`; section 2.4 "a stolen
//! credential stops at revocation"; build unit S9, lane W1-S9c).
//!
//! The one primitive is [`revoke_device`]: a device is revoked together with every live family it
//! holds, and a revocation row records why. Cancel, lockdown, removal and the expiry of a begin
//! nobody approved all use it, so a revoked device never keeps a live token family. This file also
//! holds the shared builders of the module's log lines and events.
//!
//! The specification of the revocation properties is the token server's `remove_member` and
//! `revoke_families_in` (`azlin-token` `drives.rs`): a removal revokes the member's families and
//! credentials at once. What changes: no SQL, no row MACs, a person has many devices of ONE member.

use azlin_keys::Span;
use azlin_regbase::{
    AccountId, AccountRole, CredentialNonce, DayStart, DeviceId, LeaderTime, MemberId, SealedBlob,
    SmallText,
};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, Effect, EventKind, EventSubject, LogSubject};
use crate::family;
use crate::rows::{
    DeviceRow, DeviceState, LogAction, LogActor, LogLine, MemberState, RevocationRow,
    RevocationSubject, RevokeReason,
};
use crate::store::{Change, RegistryRead};

use super::facts::{DeviceRemoveFacts, RevokedBy, WipeBy};
use super::refusal::DeviceRefusal;
use super::{nothing, refused, written, DeviceOutcome, DeviceReply, OP_DEVICE_REMOVE};

// ---- builders shared by the units of the module -------------------------------------------------

/// A closed word as a [`SmallText`]. Every word of this module is a constant that a test runs
/// through `SmallText::new`; the error arm is a broken invariant, not a lenient default.
///
/// Caller: `log_change`, `enroll::approve`, `remove`.
pub(crate) fn word(text: &'static str) -> Result<SmallText, ApplyError> {
    SmallText::new(text).map_err(|_| ApplyError::Invariant(Invariant::new("devices_word_too_long")))
}

/// One line of the account's log (the old lockdown log): the `detail` is one of this module's closed
/// words (a path of enrollment or a reason of revocation), never free text.
///
/// Caller: `enroll::approve`, `enroll::cancel`, `lockdown::lockdown`, `remove`, `revoke_member`.
pub(crate) fn log_change(
    account: AccountId,
    today: DayStart,
    action: LogAction,
    by: Option<LogActor>,
    detail: &'static str,
) -> Result<Change, ApplyError> {
    Ok(Change::AppendLog(LogLine {
        account,
        at: today,
        action,
        by,
        detail: word(detail)?,
    }))
}

/// A count of devices as the `u16` of a reply: a member has at most `MEMBER_DEVICES_MAX` rows, so
/// the error arm is a broken invariant.
///
/// Caller: `lockdown::lockdown`, `revoke_member`.
pub(crate) fn count_u16(count: usize) -> Result<u16, ApplyError> {
    u16::try_from(count).map_err(|_| ApplyError::Invariant(Invariant::new("device_count_too_big")))
}

/// The `revoked` event of a revoked device addressed to the device itself, whatever its state (a
/// revoked device must learn it: `Audience::Device`).
///
/// Caller: `device_revoked_events`, `revoke_member`.
pub(crate) fn device_event(ctx: &ApplyCtx, row: &DeviceRow) -> DerivedEvent {
    DerivedEvent {
        kind: EventKind::Revoked,
        account: row.account,
        subject: EventSubject::Device(row.device),
        audience: Audience::Device(row.device),
        index: ctx.index,
    }
}

/// The two `revoked` events of a revoked device: one to the admins and the member's remaining
/// devices, one to the device itself (planning/architecture.md section 5.13: "Security events
/// (`revoked`, ...) reach every device of the member, whatever it asked for"; a removed device must
/// learn it).
///
/// Caller: `enroll::cancel`, `lockdown::lockdown`, `remove`.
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

/// Whether `member` is an ACTIVE owner or admin of `account` (planning/architecture.md section 7.5:
/// "Any admin ... can cancel"; helpdesk, group admins, members and guests cannot).
///
/// Caller: `enroll::cancel`, `wipe`, `revoke_credential`.
pub(crate) fn is_active_admin(
    view: &impl RegistryRead,
    account: &AccountId,
    member: &MemberId,
) -> Result<bool, StoreError> {
    Ok(match view.member(account, member)? {
        Some(row) => {
            matches!(row.role, AccountRole::Owner | AccountRole::Admin)
                && row.state == MemberState::Active
        }
        None => false,
    })
}

/// Whether `device` is an ACTIVE device of `member` of `account`: a pending device signs nothing,
/// a revoked one never again (the authority table v0 of the team log).
///
/// Caller: `enroll::approve`, `enroll::cancel`, `wipe`, `revoke_credential`.
pub(crate) fn is_active_device_of(
    view: &impl RegistryRead,
    account: &AccountId,
    member: &MemberId,
    device: &DeviceId,
) -> Result<bool, StoreError> {
    Ok(match view.device(device)? {
        Some(row) => {
            row.account == *account && row.member == *member && row.state == DeviceState::Active
        }
        None => false,
    })
}

// ---- the revocation primitive ---------------------------------------------------------------------

/// What [`revoke_device`] wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The device row was not revoked before and is now.
    pub device: bool,
    /// At least one live family of the device was revoked.
    pub families: bool,
}

impl Cut {
    /// Whether anything was written.
    pub(crate) fn any(self) -> bool {
        self.device || self.families
    }
}

/// Revokes the live families of `device`, each with `why` on `today`; whether any was revoked. A
/// failed read is an error: it is never read as "no families".
///
/// Caller: `revoke_device`.
fn revoke_families(
    view: &impl RegistryRead,
    device: &DeviceId,
    today: DayStart,
    why: RevokeReason,
    changes: &mut Vec<Change>,
) -> Result<bool, StoreError> {
    let mut any = false;
    for row in view.families_of_device(device)? {
        if row.revoked_at.is_none() {
            changes.push(Change::PutFamily(family::revoke(&row, today, why)));
            any = true;
        }
    }
    Ok(any)
}

/// Revokes one device: every live family of it, its row (when it is not revoked yet) and a
/// revocation row that records why. A device that is revoked already keeps its row and its
/// revocation (the first reason stays), but a live family of it is still cut: nothing a revoked
/// device holds may stay alive.
///
/// Implements planning/architecture.md section 5.3 (`reg_revocation`: "subject (family, device,
/// member, credential nonce), `at`, `reason`") and the old `revoke_families_in`.
///
/// Caller: `enroll::cancel`, `lockdown::lockdown`, `remove`, `revoke_member`, `hold::sweep_holds`.
pub(crate) fn revoke_device(
    view: &impl RegistryRead,
    row: &DeviceRow,
    today: DayStart,
    why: RevokeReason,
    removed_seq: Option<u64>,
    changes: &mut Vec<Change>,
) -> Result<Cut, StoreError> {
    let families = revoke_families(view, &row.device, today, why, changes)?;
    let device = row.state != DeviceState::Revoked;
    if device {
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
    }
    Ok(Cut { device, families })
}

// ---- device_remove ---------------------------------------------------------------------------------

/// `device_remove` (planning/architecture.md section 5.9: "`device_add`, `device_remove`: the
/// member's own device; or a quorum (7.5)"): the device is revoked with its families, a revocation
/// row, a log line, `log_appended` to the admins and the member's devices and `revoked` to them and
/// to the removed device itself. The signer must be an ACTIVE device of the same member (the device
/// itself may remove itself) or the entry must carry the quorum. A removal of a device that is
/// revoked already is a no-op; the last device of a member may be removed (the person recovers,
/// section 7.5).
///
/// Caller: `apply_device` (`DeviceCmd::Remove`).
pub(crate) fn remove(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    facts: &DeviceRemoveFacts,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(row) = view.device(&facts.device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.account != facts.account {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    }
    let signer = view.device(&facts.signer)?;
    let (related, own_active) = match &signer {
        Some(found) if found.account == facts.account && found.member == row.member => {
            (true, found.state == DeviceState::Active)
        }
        _ => (false, false),
    };
    if !facts.quorum_met && !own_active {
        return Ok(refused(if related {
            DeviceRefusal::NotYourDevice
        } else {
            DeviceRefusal::QuorumNotMet
        }));
    }
    if row.state == DeviceState::Revoked {
        return Ok(nothing(DeviceReply::Revoked { devices: 0 }));
    }
    let today = DayStart::of(ctx.now);
    let mut changes = Vec::new();
    revoke_device(
        view,
        &row,
        today,
        RevokeReason::DeviceRemoved,
        Some(facts.entry_seq.get()),
        &mut changes,
    )?;
    changes.push(log_change(
        facts.account,
        today,
        LogAction::DeviceRemove,
        Some(LogActor::Device(facts.signer)),
        RevokeReason::DeviceRemoved.as_str(),
    )?);
    let mut events = vec![DerivedEvent {
        kind: EventKind::LogAppended,
        account: facts.account,
        subject: EventSubject::TeamLog {
            seq: facts.entry_seq,
            op: word(OP_DEVICE_REMOVE)?,
            subject: LogSubject::Device(facts.device),
        },
        audience: Audience::AdminsAndMemberDevices(row.member),
        index: ctx.index,
    }];
    events.extend(device_revoked_events(ctx, &row));
    Ok(Applied {
        changes,
        events,
        effects: Vec::new(),
        reply: DeviceOutcome::Done(DeviceReply::Revoked { devices: 1 }),
    })
}

// ---- the consequence of a member's removal ------------------------------------------------------------

/// The consequence of a `member_remove` entry (planning/architecture.md section 5.9) or of an
/// operator revocation: every device of the member (any state) and every family of it is revoked,
/// pending enrollments are cancelled with them, the member gets a revocation row and a log line,
/// the member's links are revoked through an effect, and each revoked device and the admins hear of
/// it. The member's own row is not changed here: its state and `removed_at` are the team log's
/// (the glue writes them). A second call changes nothing.
///
/// Caller: `apply_device` (`DeviceCmd::RevokeMember`); constructed by the TEAMLOG-APPLY glue and by
/// the operator path of S9d (COMMON-W1R R5, brief override P-S9c-1).
pub(crate) fn revoke_member(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    member: &MemberId,
    reason: RevokeReason,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    if view.account(account)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    }
    if view.member(account, member)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    }
    let today = DayStart::of(ctx.now);
    let mut changes = Vec::new();
    let mut events = Vec::new();
    let mut revoked = 0usize;
    let mut touched = false;
    for row in view.devices_of_member(account, member)? {
        let cut = revoke_device(view, &row, today, reason, None, &mut changes)?;
        if cut.device {
            revoked += 1;
            events.push(device_event(ctx, &row));
        }
        touched |= cut.any();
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
    if !first && !touched {
        return Ok(nothing(DeviceReply::Revoked { devices: 0 }));
    }
    Ok(Applied {
        changes,
        events,
        effects: vec![Effect::RevokeLinksOfMember {
            account: *account,
            member: *member,
        }],
        reply: DeviceOutcome::Done(DeviceReply::Revoked {
            devices: count_u16(revoked)?,
        }),
    })
}

// ---- one credential -------------------------------------------------------------------------------------

/// Revokes one credential by its nonce (planning/architecture.md section 5.3 `reg_revocation`:
/// "credential nonce"; section 2.4: "a stolen credential stops at revocation"): a revocation row
/// whose `prune_after` is the day after the credential expires (it is forgotten once it cannot be
/// used any more: `hold::sweep_revocations`). Revoking the same nonce again changes nothing. The
/// operator, an owner or admin of the account, or an active device of it may ask.
///
/// Caller: `apply_device` (`DeviceCmd::RevokeCredential`).
pub(crate) fn revoke_credential(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    nonce: &CredentialNonce,
    expires: LeaderTime,
    by: &RevokedBy,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    if view.account(account)?.is_none() {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    }
    let reason = match by {
        RevokedBy::Operator => RevokeReason::Operator,
        RevokedBy::Admin(member) => {
            if !is_active_admin(view, account, member)? {
                return Ok(refused(DeviceRefusal::NotYourDevice));
            }
            RevokeReason::Operator
        }
        RevokedBy::Device(device) => {
            let Some(row) = view.device(device)? else {
                return Ok(refused(DeviceRefusal::NoSuchDevice));
            };
            if row.account != *account || row.state != DeviceState::Active {
                return Ok(refused(DeviceRefusal::NotActive));
            }
            RevokeReason::Compromised
        }
    };
    let subject = RevocationSubject::CredentialNonce(*nonce);
    if view.revocation(&subject)?.is_some() {
        return Ok(nothing(DeviceReply::None));
    }
    // the credential cannot be used from the day after its expiry on: the row may go then. A time so
    // far ahead that a day cannot be added is `None`: the row is kept for ever (the safe side).
    let prune_after = DayStart::of(expires).plus_days(Span::days(1));
    Ok(written(
        vec![Change::PutRevocation(RevocationRow {
            subject,
            at: DayStart::of(ctx.now),
            reason,
            prune_after,
        })],
        DeviceReply::None,
    ))
}

// ---- wipe, push, p2p ----------------------------------------------------------------------------------------

/// A request that a device wipes itself (planning/architecture.md section 5.3
/// `wipe_requested_at`: "a wipe the client honours"; section 5.13 event `wipe_requested`). An active
/// device of the same member, or an owner or admin of the account whose scope holds the member
/// (`in_scope`), may ask; the device itself, a plain member, helpdesk and an admin out of scope may
/// not. The first request sets the day and tells the device; a second one keeps the day and tells
/// nobody.
///
/// Caller: `apply_device` (`DeviceCmd::WipeRequest`).
pub(crate) fn wipe(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    device: &DeviceId,
    by: &WipeBy,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(row) = view.device(device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.account != *account {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    }
    let allowed = match by {
        WipeBy::OtherDevice(other) => {
            other != device && is_active_device_of(view, account, &row.member, other)?
        }
        WipeBy::Admin { member, in_scope } => *in_scope && is_active_admin(view, account, member)?,
    };
    if !allowed {
        return Ok(refused(DeviceRefusal::NotYourDevice));
    }
    if row.wipe_requested_at.is_some() {
        return Ok(nothing(DeviceReply::None));
    }
    let event = DerivedEvent {
        kind: EventKind::WipeRequested,
        account: *account,
        subject: EventSubject::Device(*device),
        audience: Audience::Device(*device),
        index: ctx.index,
    };
    Ok(Applied {
        changes: vec![Change::PutDevice(DeviceRow {
            wipe_requested_at: Some(DayStart::of(ctx.now)),
            ..row
        })],
        events: vec![event],
        effects: Vec::new(),
        reply: DeviceOutcome::Done(DeviceReply::None),
    })
}

/// `push_register` (planning/architecture.md section 5.3 `push_sealed`: "push token sealed to the
/// push relay's key"): the device sets its own sealed push token; the last write wins and nothing
/// else changes. Only an ACTIVE device may.
///
/// Caller: `apply_device` (`DeviceCmd::PushSet`).
pub(crate) fn set_push(
    view: &impl RegistryRead,
    device: &DeviceId,
    caller: &DeviceId,
    sealed: &SealedBlob,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    if caller != device {
        return Ok(refused(DeviceRefusal::NotYourDevice));
    }
    let Some(row) = view.device(device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.state != DeviceState::Active {
        return Ok(refused(DeviceRefusal::NotActive));
    }
    if row.push_sealed.as_ref() == Some(sealed) {
        return Ok(nothing(DeviceReply::None));
    }
    Ok(written(
        vec![Change::PutDevice(DeviceRow {
            push_sealed: Some(sealed.clone()),
            ..row
        })],
        DeviceReply::None,
    ))
}

/// The device's own iroh id for LAN sync and calls (planning/architecture.md section 5.3 `p2p_id`):
/// the last write wins and nothing else changes. Only an ACTIVE device may.
///
/// Caller: `apply_device` (`DeviceCmd::P2pSet`).
pub(crate) fn set_p2p(
    view: &impl RegistryRead,
    device: &DeviceId,
    caller: &DeviceId,
    id: &[u8; 32],
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    if caller != device {
        return Ok(refused(DeviceRefusal::NotYourDevice));
    }
    let Some(row) = view.device(device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.state != DeviceState::Active {
        return Ok(refused(DeviceRefusal::NotActive));
    }
    if row.p2p_id == Some(*id) {
        return Ok(nothing(DeviceReply::None));
    }
    Ok(written(
        vec![Change::PutDevice(DeviceRow {
            p2p_id: Some(*id),
            ..row
        })],
        DeviceReply::None,
    ))
}
