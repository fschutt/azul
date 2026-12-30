//! Enrollment: begin, approve, cancel (planning/architecture.md section 7.5 "Enrollment and
//! recovery that an attacker cannot use", section 5.3 `reg_device` columns `state`, `enrolled_by`,
//! `hold_until`, `evidence`, section 5.9 `device_add`, section 5.10 `device_approval`,
//! `max_devices_per_member`, `enroll_hold_s`; build unit S9, lane W1-S9c).
//!
//! Three messages (DRIFT D-4 of the brief: the plan names the verbs, not who sends what):
//!
//! 1. BEGIN by the new device, before any credential: it registers its keys and is `Pending`,
//!    silently (no event: nothing is announced until somebody approves). It can do nothing until
//!    then: no credential, no family, no wrap.
//! 2. APPROVE is the logged `device_add` entry (the facts of the team log's verifier): the person's
//!    own active device approves and the device is `Active` at once; a quorum of admins or a
//!    recovery makes it `Pending` with an EXACT `hold_until = now + the policy's enroll_hold`, and
//!    the tick ends the hold. Every approval emits `log_appended` to every admin and to the
//!    person's devices, in the same `Applied` that writes the pending row: the notice is never
//!    later than the state.
//! 3. FINISH by the new device (see `finish`): with a proof of its device key it claims its first
//!    token family.
//!
//! A pending device can be cancelled by any admin or any active device of the person (the veto of
//! section 12 E2): it becomes `Revoked` for good.

use azlin_regbase::{AccountId, DayStart, DeviceId, LeaderTime, MemberId, MemberKind, SealedBlob};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject, LogSubject};
use crate::policy::{DeviceApproval, PolicyCore};
use crate::rows::{
    DeviceEvidence, DeviceRow, DeviceState, EnrolledBy, LogAction, LogActor, MemberState,
    RevocationSubject, RevokeReason,
};
use crate::store::{Change, RegistryRead};

use super::facts::{Canceller, DeviceAddFacts, DeviceKeys, RecoveryEvidence};
use super::hold::is_stale_begin;
use super::limits::{devices_cap, MAX_PENDING_PER_MEMBER};
use super::refusal::DeviceRefusal;
use super::revoke::{
    device_revoked_events, is_active_admin, is_active_device_of, log_change, revoke_device, word,
};
use super::{nothing, refused, DeviceOutcome, DeviceReply, OP_DEVICE_ADD};

/// The end of a hold that starts with this entry: the leader's stamp plus the policy's
/// `enroll_hold`, an EXACT time (planning/architecture.md section 5.3: `hold_until` is the one time
/// column that is not a day start). An overflow is a broken invariant (a hold that never ends).
///
/// Caller: `approve`.
fn hold_end(ctx: &ApplyCtx, policy: &PolicyCore) -> Result<LeaderTime, ApplyError> {
    ctx.now
        .checked_add(policy.enroll_hold)
        .ok_or_else(|| ApplyError::Invariant(Invariant::new("hold_until_overflow")))
}

/// `device_enroll_begin` (planning/architecture.md section 7.4: "A second device is enrolled from
/// the first (QR code and fingerprint phrase) or with the recovery code (D51)"): the new device
/// registers its keys, a label sealed to the member and the kind of evidence it has. It is
/// `Pending` with no hold, never anything else, and a begin never overwrites a row.
///
/// Refused: `NoSuchAccount`, `NoSuchMember`, `NotAPerson` (an app principal has no devices),
/// `MemberNotActive` (removed, suspended or not joined), `CredentialsRevoked` (the member has a
/// revocation row), `DeviceExists` (a device with this id exists with other keys or in another
/// member, or it is revoked), `DevicesFull` (active plus pending devices at the policy's
/// `max_devices_per_member`, clamped to the hard maximum), `TooManyPending`
/// ([`MAX_PENDING_PER_MEMBER`] pending). The same begin again changes nothing. A begin nobody
/// approved for longer than the TTL counts for nothing against the limits (it is expired by the
/// sweep), so three stale begins never lock a member out of enrolling.
///
/// The row's `enrolled_by` is not known yet; it is `Quorum` (the strictest of the paths that wait)
/// until the approval sets it (DRIFT X-DELTA-W1S9C-3).
///
/// Caller: `apply_device` (`DeviceCmd::EnrollBegin`, origin: before any credential).
pub(crate) fn begin(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    member: &MemberId,
    device: &DeviceId,
    keys: &DeviceKeys,
    label_sealed: Option<&SealedBlob>,
    evidence: Option<DeviceEvidence>,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(account_row) = view.account(account)? else {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    };
    let Some(member_row) = view.member(account, member)? else {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    };
    if member_row.kind != MemberKind::Person {
        return Ok(refused(DeviceRefusal::NotAPerson));
    }
    if member_row.state != MemberState::Active {
        return Ok(refused(DeviceRefusal::MemberNotActive));
    }
    if view
        .revocation(&RevocationSubject::Member(*account, *member))?
        .is_some()
    {
        return Ok(refused(DeviceRefusal::CredentialsRevoked));
    }
    if let Some(existing) = view.device(device)? {
        let same = existing.account == *account
            && existing.member == *member
            && existing.keys == keys.bundles
            && existing.hardware == keys.hardware;
        if same && existing.state != DeviceState::Revoked {
            return Ok(nothing(DeviceReply::Enrolled {
                hold_until: existing.hold_until,
            }));
        }
        return Ok(refused(DeviceRefusal::DeviceExists));
    }
    let today = DayStart::of(ctx.now);
    let mut live = 0usize;
    let mut pending = 0usize;
    for row in view.devices_of_member(account, member)? {
        match row.state {
            DeviceState::Active => live += 1,
            DeviceState::Pending => {
                if !is_stale_begin(&row, today) {
                    live += 1;
                    pending += 1;
                }
            }
            DeviceState::Revoked => {}
        }
    }
    if live >= usize::from(devices_cap(&account_row.policy.core)) {
        return Ok(refused(DeviceRefusal::DevicesFull));
    }
    if pending >= usize::from(MAX_PENDING_PER_MEMBER) {
        return Ok(refused(DeviceRefusal::TooManyPending));
    }
    let row = DeviceRow {
        device: *device,
        account: *account,
        member: *member,
        keys: keys.bundles.clone(),
        hardware: keys.hardware,
        state: DeviceState::Pending,
        enrolled_by: EnrolledBy::Quorum,
        hold_until: None,
        evidence,
        label_sealed: label_sealed.cloned(),
        push_sealed: None,
        p2p_id: None,
        wipe_requested_at: None,
        last_seen: today,
        added_seq: 0,
        removed_seq: None,
    };
    Ok(Applied {
        changes: vec![Change::PutDevice(row)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: DeviceOutcome::Done(DeviceReply::Enrolled { hold_until: None }),
    })
}

/// The approval of a pending device: the logged `device_add` (planning/architecture.md section 5.9
/// "`device_add`, `device_remove`: the member's own device; or a quorum (7.5)"; section 7.5 table).
///
/// - `EnrolledBy::OwnDevice`: the signer must be an ACTIVE device of the same member (not the new
///   device itself); the device is `Active` at once, with no hold.
/// - `EnrolledBy::Quorum`: the verified entry must carry the quorum and the account's
///   `device_approval` must allow it; the device stays `Pending` with `hold_until` = now plus the
///   policy's `enroll_hold`, exact.
/// - `EnrolledBy::Code` and `EnrolledBy::Contacts`: for a MANAGED member the evidence must say the fresh single sign-on
///   attestation AND the escrow opening happened (each necessary, neither sufficient); for an
///   unmanaged member (personal, family) the hold alone applies (the passkey and code wraps are on
///   by default there, section 5.5). The device stays `Pending` with the hold, exact.
///
/// The keys the entry names must be the keys the device registered, the member must be active, and
/// only a pending device that was not approved yet can be approved: an approval never restarts a
/// hold. The `log_appended` notice (op `device_add`, subject the device) goes to every admin and to
/// the person's devices in the same `Applied` as the row.
///
/// Caller: `apply_device` (`DeviceCmd::EnrollApprove`); the facts come from the TEAMLOG-APPLY glue.
pub(crate) fn approve(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    facts: &DeviceAddFacts,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(account_row) = view.account(&facts.account)? else {
        return Ok(refused(DeviceRefusal::NoSuchAccount));
    };
    let Some(member_row) = view.member(&facts.account, &facts.member)? else {
        return Ok(refused(DeviceRefusal::NoSuchMember));
    };
    if member_row.state != MemberState::Active {
        return Ok(refused(DeviceRefusal::MemberNotActive));
    }
    let Some(row) = view.device(&facts.device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.account != facts.account || row.member != facts.member {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    }
    match row.state {
        DeviceState::Revoked => return Ok(refused(DeviceRefusal::CredentialsRevoked)),
        DeviceState::Active => return Ok(refused(DeviceRefusal::DeviceExists)),
        DeviceState::Pending => {
            if row.hold_until.is_some() {
                return Ok(refused(DeviceRefusal::DeviceExists));
            }
        }
    }
    if row.keys != facts.keys.bundles || row.hardware != facts.keys.hardware {
        return Ok(refused(DeviceRefusal::KeysDiffer));
    }
    let (state, hold_until) = match facts.path {
        EnrolledBy::OwnDevice => {
            let signed = match facts.signer {
                Some(signer) => {
                    signer != facts.device
                        && is_active_device_of(view, &facts.account, &facts.member, &signer)?
                }
                None => false,
            };
            if !signed {
                return Ok(refused(DeviceRefusal::NotYourDevice));
            }
            (DeviceState::Active, None)
        }
        EnrolledBy::Quorum => {
            if !facts.quorum_met {
                return Ok(refused(DeviceRefusal::QuorumNotMet));
            }
            if account_row.policy.core.device_approval == DeviceApproval::SelfOnly {
                return Ok(refused(DeviceRefusal::ApprovalNotAllowed));
            }
            (
                DeviceState::Pending,
                Some(hold_end(ctx, &account_row.policy.core)?),
            )
        }
        // The first device of an account or of an invited person comes with an entry of its own, and nobody approves it here.
        EnrolledBy::Genesis | EnrolledBy::Invite => {
            return Ok(refused(DeviceRefusal::ApprovalNotAllowed));
        }
        EnrolledBy::Code | EnrolledBy::Contacts => {
            if member_row.managed {
                let enough = matches!(
                    facts.recovery,
                    Some(RecoveryEvidence {
                        sso_ok: true,
                        escrow_opened: true
                    })
                );
                if !enough {
                    return Ok(refused(DeviceRefusal::RecoveryEvidence));
                }
            }
            (
                DeviceState::Pending,
                Some(hold_end(ctx, &account_row.policy.core)?),
            )
        }
    };
    let today = DayStart::of(ctx.now);
    let approved = DeviceRow {
        state,
        enrolled_by: facts.path,
        hold_until,
        added_seq: facts.entry_seq.get(),
        ..row
    };
    let changes = vec![
        Change::PutDevice(approved),
        log_change(
            facts.account,
            today,
            LogAction::DeviceAdd,
            facts.signer.map(LogActor::Device),
            facts.path.as_str(),
        )?,
    ];
    let notice = DerivedEvent {
        kind: EventKind::LogAppended,
        account: facts.account,
        subject: EventSubject::TeamLog {
            seq: facts.entry_seq,
            op: word(OP_DEVICE_ADD)?,
            subject: LogSubject::Device(facts.device),
        },
        audience: Audience::AdminsAndMemberDevices(facts.member),
        index: ctx.index,
    };
    Ok(Applied {
        changes,
        events: vec![notice],
        effects: Vec::new(),
        reply: DeviceOutcome::Done(DeviceReply::Enrolled { hold_until }),
    })
}

/// The veto (planning/architecture.md section 7.5: "Any admin or any of the person's devices can
/// cancel"; section 12 E2: "an existing device sees every request and can veto it"): an owner or
/// admin of the account, or an ACTIVE device of the same member, cancels a PENDING device: it
/// becomes `Revoked` (reason `Cancelled`) for good, its families are revoked, and the admins, the
/// person's devices and the cancelled device hear of it.
///
/// Refused: a device of another member, a plain member, helpdesk, a group admin, a guest, a pending
/// or revoked device as the canceller (`NotYourDevice`), and an ACTIVE target (`NotActive`: use
/// remove). Cancelling a device that is revoked already is a no-op.
///
/// Caller: `apply_device` (`DeviceCmd::EnrollCancel`).
pub(crate) fn cancel(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    device: &DeviceId,
    by: &Canceller,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(row) = view.device(device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.account != *account {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    }
    let actor = match by {
        Canceller::Admin(member) => {
            if !is_active_admin(view, account, member)? {
                return Ok(refused(DeviceRefusal::NotYourDevice));
            }
            LogActor::Member(*member)
        }
        Canceller::OwnDevice(own) => {
            if !is_active_device_of(view, account, &row.member, own)? {
                return Ok(refused(DeviceRefusal::NotYourDevice));
            }
            LogActor::Device(*own)
        }
    };
    match row.state {
        DeviceState::Revoked => return Ok(nothing(DeviceReply::Revoked { devices: 0 })),
        DeviceState::Active => return Ok(refused(DeviceRefusal::NotActive)),
        DeviceState::Pending => {}
    }
    let today = DayStart::of(ctx.now);
    let mut changes = Vec::new();
    revoke_device(
        view,
        &row,
        today,
        RevokeReason::Cancelled,
        None,
        &mut changes,
    )?;
    changes.push(log_change(
        *account,
        today,
        LogAction::DeviceRemove,
        Some(actor),
        RevokeReason::Cancelled.as_str(),
    )?);
    Ok(Applied {
        changes,
        events: device_revoked_events(ctx, &row).to_vec(),
        effects: Vec::new(),
        reply: DeviceOutcome::Done(DeviceReply::Revoked { devices: 1 }),
    })
}
