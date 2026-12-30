//! Devices, enrollment and its hold, lockdown, revocation (planning/architecture.md section 7.5
//! "Enrollment and recovery that an attacker cannot use", section 7.4, section 5.3 `reg_device` and
//! `reg_revocation`, section 5.9 `device_add` and `device_remove`, section 5.10 `device_approval`,
//! `max_devices_per_member` and `enroll_hold_s`, section 5.13 events `log_appended`, `revoked` and
//! `wipe_requested`, section 2.5 verbs `account_lockdown`, `device_enroll_begin`, `device_enroll_finish`,
//! `device_remove` and `push_register`; build unit S9, lane W1-S9c).
//!
//! The registry's side of enrollment and revocation, as pure functions over `RegistryRead`: every
//! transition is `(view, ApplyCtx, command) -> changes, events, effects and a reply`. The authority
//! of a membership change is a SIGNED team-log entry; this module never parses or verifies one, it
//! takes its VERIFIED FACTS ([`DeviceAddFacts`], [`DeviceRemoveFacts`]) and applies their
//! consequences on the rows. The facts and [`DeviceCmd::RevokeMember`] are constructed only by the
//! TEAMLOG-APPLY glue of the integration unit (COMMON-W1R R5, brief override P-S9c-1).
//!
//! | file | what |
//! |---|---|
//! | `facts` | `DeviceAddFacts`, `DeviceRemoveFacts`, `DeviceKeys`, `RecoveryEvidence`, `Canceller`, `WipeBy`, `RevokedBy` |
//! | `enroll` | begin, approve, cancel |
//! | `finish` | the first token family of an active device |
//! | `lockdown` | "lock down from this device" |
//! | `revoke` | device removal, member removal, one credential, wipe, push, p2p; the revocation primitive |
//! | `hold` | `wraps_releasable`, the tick's sweeps `sweep_holds` and `sweep_revocations` |
//! | `limits` | the structural caps of the device rows |
//! | `refusal` | `DeviceRefusal` |
//!
//! What the integration units do (NOT this lane): the `RaftRequest` variants and the verbs in
//! `s3d/native` (S9i's `Command::Device`), S17's call into `EnrollApprove`, `Remove` and
//! `RevokeMember` (TEAMLOG-APPLY), S15's call of `wraps_releasable` before it serves a wrap, S16's
//! consumption of `Effect::RevokeLinksOfMember`, the enrollment DECISIONS of `azlin-enroll`
//! (ENROLL-WIRE replaces the rates and the hold length per path by calls to it and keeps these
//! state transitions, DRIFT D-4b), and the operator verb `azctl account revoke` (S9d, S9-int).

pub mod facts;
pub mod hold;
pub mod limits;
pub mod refusal;

mod enroll;
mod finish;
mod lockdown;
mod revoke;

use azlin_regbase::{
    AccountId, CredentialNonce, DeviceId, FamilyId, Generation, LeaderTime, MemberId, SealedBlob,
    TokenHash,
};

use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::rows::{DeviceEvidence, ProofOnConnection, RevokeReason};
use crate::store::{Change, RegistryRead};

pub use facts::{
    Canceller, DeviceAddFacts, DeviceKeys, DeviceRemoveFacts, RecoveryEvidence, RevokedBy, WipeBy,
};
pub use hold::{sweep_holds, sweep_revocations, wraps_releasable, Releasable, SweepReport};
pub use limits::{
    devices_cap, DEVICES_PER_MEMBER_HARD_MAX, MAX_PENDING_PER_MEMBER, PENDING_BEGIN_TTL,
};
pub use refusal::DeviceRefusal;

// The team log takes devices and people out with the same steps.
pub(crate) use revoke::{
    device_event, device_revoked_events, log_change, revoke_device, revoke_member,
};

/// The operation word of the `log_appended` notice of an approval: the team log's `device_add`.
const OP_DEVICE_ADD: &str = "device_add";

/// The operation word of the `log_appended` notice of a removal: the team log's `device_remove`.
const OP_DEVICE_REMOVE: &str = "device_remove";

/// The commands of the session plane that change devices (planning/architecture.md section 2.5).
/// `caller` is the device the dispatcher took from the VERIFIED credential (S9g); the facts come
/// from the team log's verifier through the TEAMLOG-APPLY glue.
///
/// Implements planning/architecture.md section 2.5 (verbs `account_lockdown`, `device_enroll_begin`,
/// `device_enroll_finish`, `device_remove`, `push_register`) and section 7.5.
///
/// Caller: `apply_device`; S9i's `Command::Device` wraps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceCmd {
    /// `device_enroll_begin`: the new device registers its keys before any credential. It is
    /// `Pending`, never anything else.
    EnrollBegin {
        /// The account.
        account: AccountId,
        /// The member the device is for.
        member: MemberId,
        /// The new device's id, drawn by the new device.
        device: DeviceId,
        /// The new device's keys.
        keys: DeviceKeys,
        /// The device's name, sealed to the member.
        label_sealed: Option<SealedBlob>,
        /// The device evidence, if it has any.
        evidence: Option<DeviceEvidence>,
    },
    /// The logged `device_add`: the person's own device approves at once; a quorum and a recovery
    /// start the hold.
    EnrollApprove(DeviceAddFacts),
    /// `device_enroll_finish`: the new device claims its first token family with a device-key proof.
    EnrollFinish {
        /// The account.
        account: AccountId,
        /// The device.
        device: DeviceId,
        /// The proof of the device key, and the connection it is over.
        proof: ProofOnConnection,
        /// The family id the proposer drew (ignored when the device holds a family already).
        family: FamilyId,
        /// The hash of the token the dispatcher drew.
        new_hash: TokenHash,
    },
    /// An admin or an active device of the person cancels a pending enrollment (the veto).
    EnrollCancel {
        /// The account.
        account: AccountId,
        /// The pending device.
        device: DeviceId,
        /// Who cancels.
        by: Canceller,
    },
    /// `device_remove`: the logged removal of a device.
    Remove(DeviceRemoveFacts),
    /// `lockdown`: every other device of the member is revoked, the asking device keeps working.
    Lockdown {
        /// The account.
        account: AccountId,
        /// The member that locks down.
        member: MemberId,
        /// The asking device (from the verified credential).
        caller: DeviceId,
        /// The hash of the token the asker's family rotates to.
        new_hash: TokenHash,
    },
    /// The consequence of a `member_remove` entry or of an operator revocation: every device and
    /// family of the member is revoked.
    RevokeMember {
        /// The account.
        account: AccountId,
        /// The member.
        member: MemberId,
        /// Why.
        reason: RevokeReason,
    },
    /// Revokes one credential by its nonce.
    RevokeCredential {
        /// The account.
        account: AccountId,
        /// The credential's nonce.
        nonce: CredentialNonce,
        /// When the credential expires: the row may be forgotten the day after.
        expires: LeaderTime,
        /// Who asks.
        by: RevokedBy,
    },
    /// A request that a device wipes itself.
    WipeRequest {
        /// The account.
        account: AccountId,
        /// The device to wipe.
        device: DeviceId,
        /// Who asks.
        by: WipeBy,
    },
    /// `push_register`: the device sets its sealed push token.
    PushSet {
        /// The device.
        device: DeviceId,
        /// The device the credential belongs to: it must be `device`.
        caller: DeviceId,
        /// The push token, sealed to the push relay's key.
        sealed: SealedBlob,
    },
    /// The device sets its iroh id for LAN sync and calls.
    P2pSet {
        /// The device.
        device: DeviceId,
        /// The device the credential belongs to: it must be `device`.
        caller: DeviceId,
        /// The iroh id.
        id: [u8; 32],
    },
}

/// What a device command answers when it was done.
///
/// Caller: `DeviceOutcome::Done`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceReply {
    /// Nothing to tell: a push, a p2p id, a wipe request, a credential revocation, or a repeat.
    None,
    /// The device is enrolled as far as this command goes: `hold_until` is the end of its hold, if
    /// it has one (a begin and an own-device approval have none).
    Enrolled {
        /// The exact time the hold ends.
        hold_until: Option<LeaderTime>,
    },
    /// The first token family: its generation (0 for the first answer, more for a lost one that
    /// was answered again).
    FirstFamily {
        /// The family's generation after this command.
        generation: Generation,
    },
    /// A lockdown: how many other devices were revoked.
    LockedDown {
        /// The number of devices revoked.
        revoked: u16,
    },
    /// A removal, a cancel or a member's removal: how many devices were revoked now.
    Revoked {
        /// The number of devices revoked by this command.
        devices: u16,
    },
}

/// The outcome of a device command: done, or refused with no effect.
///
/// Caller: `apply_device`; S9i's `Reply::Device`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceOutcome {
    /// The command was applied (or was a repeat that changes nothing).
    Done(DeviceReply),
    /// The command was refused: no change, no event, no effect.
    Refused(DeviceRefusal),
}

/// A refusal: no change, no event, no effect.
pub(crate) fn refused(refusal: DeviceRefusal) -> Applied<DeviceOutcome> {
    Applied::nothing(DeviceOutcome::Refused(refusal))
}

/// A command that was fine and changes nothing (a repeat, a no-op).
pub(crate) fn nothing(reply: DeviceReply) -> Applied<DeviceOutcome> {
    Applied::nothing(DeviceOutcome::Done(reply))
}

/// A command that writes `changes` and tells nothing to anybody.
pub(crate) fn written(changes: Vec<Change>, reply: DeviceReply) -> Applied<DeviceOutcome> {
    Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: DeviceOutcome::Done(reply),
    }
}

/// Applies one device command: the changes, events and effects of its entry and its reply. A
/// refusal is an `Ok` with no change; an `Err` is a store failure (a failed read is never read as
/// an absent row) or a broken invariant of the registry.
///
/// Implements planning/architecture.md section 7.5, section 5.9 and section 2.5.
///
/// Caller: S9i's `apply` (`Command::Device`).
pub fn apply_device(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &DeviceCmd,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    match cmd {
        DeviceCmd::EnrollBegin {
            account,
            member,
            device,
            keys,
            label_sealed,
            evidence,
        } => enroll::begin(
            view,
            ctx,
            account,
            member,
            device,
            keys,
            label_sealed.as_ref(),
            *evidence,
        ),
        DeviceCmd::EnrollApprove(facts) => enroll::approve(view, ctx, facts),
        DeviceCmd::EnrollFinish {
            account,
            device,
            proof,
            family,
            new_hash,
        } => finish::finish(view, ctx, account, device, proof, family, new_hash),
        DeviceCmd::EnrollCancel {
            account,
            device,
            by,
        } => enroll::cancel(view, ctx, account, device, by),
        DeviceCmd::Remove(facts) => revoke::remove(view, ctx, facts),
        DeviceCmd::Lockdown {
            account,
            member,
            caller,
            new_hash,
        } => lockdown::lockdown(view, ctx, account, member, caller, new_hash),
        DeviceCmd::RevokeMember {
            account,
            member,
            reason,
        } => revoke::revoke_member(view, ctx, account, member, *reason),
        DeviceCmd::RevokeCredential {
            account,
            nonce,
            expires,
            by,
        } => revoke::revoke_credential(view, ctx, account, nonce, *expires, by),
        DeviceCmd::WipeRequest {
            account,
            device,
            by,
        } => revoke::wipe(view, ctx, account, device, by),
        DeviceCmd::PushSet {
            device,
            caller,
            sealed,
        } => revoke::set_push(view, device, caller, sealed),
        DeviceCmd::P2pSet { device, caller, id } => revoke::set_p2p(view, device, caller, id),
    }
}

#[cfg(test)]
mod tests;
