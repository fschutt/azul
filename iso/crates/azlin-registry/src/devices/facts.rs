//! What the team log's verifier hands over, and who asks (planning/architecture.md section 5.9
//! "`device_add`, `device_remove`: the member's own device; or a quorum (7.5)" and "The server
//! enforces only what was signed"; section 7.5; build unit S9, lane W1-S9c).
//!
//! The authority of a membership change is a SIGNED team-log entry. This module never parses or
//! verifies one: it takes the VERIFIED FACTS ([`DeviceAddFacts`], [`DeviceRemoveFacts`]) and applies
//! their consequences on the registry's rows, re-checking only what the registry itself holds (the
//! state of the devices and members the facts name). The facts are constructed ONLY by the
//! TEAMLOG-APPLY glue of the integration unit, from `azlin_teamlog::Effects` (COMMON-W1R R5, brief
//! override P-S9c-1): no azul crate names these types.

use azlin_keys::ChainSeq;
use azlin_regbase::{AccountId, DeviceId, HardwareKey, MemberId, StrongColumns};

use crate::rows::EnrolledBy;

/// The public keys of a device (planning/architecture.md section 5.3 `kem_pub`, `sig_pub`,
/// `hardware_key`). Public data.
///
/// Caller: `DeviceCmd::EnrollBegin` (the new device registers them) and `DeviceAddFacts::keys` (the
/// approving entry names them: DRIFT X-DELTA-W1S9C-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceKeys {
    /// The device's two bundles: what is sealed to it and what its signatures are checked with, each a
    /// classical and a post-quantum key together.
    pub bundles: StrongColumns,
    /// The key in the device's security chip, when the device has one. From the first proof on the
    /// device signs with it too.
    pub hardware: Option<HardwareKey>,
}

/// What a recovery needs besides the hold, as the key agent and the team log's verifier checked it
/// (planning/architecture.md section 7.5 table row "recovery": "a fresh SSO attestation for the
/// person (necessary, never sufficient), plus escrow opened by the threshold (7.6), plus the
/// hold").
///
/// Caller: `DeviceAddFacts::recovery`; the TEAMLOG-APPLY glue builds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryEvidence {
    /// A fresh single sign-on attestation for this person was verified.
    pub sso_ok: bool,
    /// The escrow of this person was opened by the threshold.
    pub escrow_opened: bool,
}

/// A verified `device_add` entry (planning/architecture.md section 5.9: "the member's own device;
/// or a quorum (7.5)"): chain, signature, role and quorum were checked by the team log. The
/// registry checks the rest against its own rows: the pending device, its keys, the approving
/// device's state, the policy's `device_approval`, the evidence of a recovery.
///
/// Caller: `DeviceCmd::EnrollApprove`; constructed only by the TEAMLOG-APPLY glue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceAddFacts {
    /// The account.
    pub account: AccountId,
    /// The member the new device is for.
    pub member: MemberId,
    /// The new device.
    pub device: DeviceId,
    /// The keys the signed entry names for the new device: they must be the keys the device
    /// registered with `device_enroll_begin` (the fingerprint phrase the approver compared is over
    /// them). An addition to the brief: DRIFT X-DELTA-W1S9C-1.
    pub keys: DeviceKeys,
    /// How the device is approved: own device, quorum or recovery code.
    pub path: EnrolledBy,
    /// The approving device, for `EnrolledBy::OwnDevice`: it must be an active device of the same
    /// member.
    pub signer: Option<DeviceId>,
    /// Whether the verified entry carries the account's quorum (for `EnrolledBy::Quorum`).
    pub quorum_met: bool,
    /// The evidence of a recovery (for `EnrolledBy::Code` and `EnrolledBy::Contacts`).
    pub recovery: Option<RecoveryEvidence>,
    /// The entry's position in the team log: becomes the device's `added_seq`
    /// (`VerifyAt::ChainSeq`). An addition to the brief: DRIFT X-DELTA-W1S9C-2.
    pub entry_seq: ChainSeq,
    /// The entry's hash. Carried for the dispatcher's audit trail; the registry has no column for
    /// it (planning/architecture.md section 5.3) and stores nothing of it.
    pub entry_hash: [u8; 32],
}

/// A verified `device_remove` entry (planning/architecture.md section 5.9): chain, signature, role
/// and quorum were checked by the team log.
///
/// Caller: `DeviceCmd::Remove`; constructed only by the TEAMLOG-APPLY glue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRemoveFacts {
    /// The account.
    pub account: AccountId,
    /// The device to remove.
    pub device: DeviceId,
    /// The device that signed the entry: an active device of the same member, the device itself,
    /// or the first signer of the quorum.
    pub signer: DeviceId,
    /// Whether the verified entry carries the account's quorum.
    pub quorum_met: bool,
    /// The entry's position in the team log: becomes the device's `removed_seq`. An addition to
    /// the brief: DRIFT X-DELTA-W1S9C-2.
    pub entry_seq: ChainSeq,
    /// The entry's hash (carried, not stored: see `DeviceAddFacts::entry_hash`).
    pub entry_hash: [u8; 32],
}

/// Who cancels a pending enrollment (planning/architecture.md section 7.5: "Any admin or any of
/// the person's devices can cancel").
///
/// Caller: `DeviceCmd::EnrollCancel`; the dispatcher builds it from the verified credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Canceller {
    /// An owner or admin of the account, by member id.
    Admin(MemberId),
    /// An ACTIVE device of the same member as the pending device.
    OwnDevice(DeviceId),
}

/// Who asks for a wipe (planning/architecture.md section 5.3 `wipe_requested_at`: "a wipe the
/// client honours").
///
/// Caller: `DeviceCmd::WipeRequest`; the dispatcher builds it from the verified credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipeBy {
    /// An active device of the same member.
    OtherDevice(DeviceId),
    /// An owner or admin of the account; `in_scope` is whether the device's member is inside the
    /// admin's scope (the dispatcher computes it: the registry has no group tree).
    Admin {
        /// The admin.
        member: MemberId,
        /// Whether the wiped device's member is in the admin's scope.
        in_scope: bool,
    },
}

/// Who revokes one credential by its nonce (planning/architecture.md section 5.3 `reg_revocation`:
/// "subject (family, device, member, credential nonce)"). The brief names the type without
/// defining it: DRIFT X-DELTA-W1S9C-9.
///
/// Caller: `DeviceCmd::RevokeCredential`; the dispatcher builds it (the operator's row is verified
/// by S9d and S45 before it gets here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokedBy {
    /// The operator (a signed operator row, verified upstream).
    Operator,
    /// An owner or admin of the account.
    Admin(MemberId),
    /// An active device of the account (a sign-out, or a credential it believes leaked).
    Device(DeviceId),
}
