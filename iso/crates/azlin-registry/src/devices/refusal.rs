//! The refusals of the device commands (planning/architecture.md section 2.5 status table: each
//! refusal has a status and its class says how the client retries; section 1.4 rule 10 "Every error
//! has one class"; build unit S9, lane W1-S9c).
//!
//! A refusal changes nothing: the apply answers `Ok` with a reply that carries it and no change,
//! no event and no effect. Its reason is a machine word, unique within this module; the words of
//! the brief are the first ten variants, the others are DRIFT X-DELTA-W1S9C-11.

use azlin_regbase::LeaderTime;

use crate::apply::{Code, Refusal};

/// Why a device command was refused.
///
/// Implements planning/architecture.md section 2.5 (status codes) and section 7.5.
///
/// Caller: `DeviceOutcome::Refused`; S9i's dispatcher answers with `code` and `reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceRefusal {
    /// The asking or signing device is not one that may do this to that device (`forbidden`,
    /// `not_your_device`): another member's device, a pending or revoked device, the device itself.
    NotYourDevice,
    /// A recovery of a managed member needs a fresh single sign-on attestation AND an escrow
    /// opened by the threshold (`forbidden`, `recovery_evidence`).
    RecoveryEvidence,
    /// The device is not active (`forbidden`, `not_active`): a lockdown from a pending, revoked or
    /// foreign device, a cancel of an active device (use remove), a push or p2p id of a device that
    /// is not active.
    NotActive,
    /// The member has the most devices the policy allows (`quota_exceeded`, `devices_full`).
    DevicesFull,
    /// The member has the most enrollments pending (`retry_after`, `too_many_pending`).
    TooManyPending,
    /// The device is still in its enrollment hold or was not approved yet (`retry_after`,
    /// `device_pending`); `hold_until` is when the hold ends, when there is one.
    DevicePending {
        /// The exact time the hold ends; `None` for an enrollment nobody approved yet.
        hold_until: Option<LeaderTime>,
    },
    /// A device with this id exists already (`conflict`, `device_exists`).
    DeviceExists,
    /// There is no such device in this account (`not_found`, `no_such_device`).
    NoSuchDevice,
    /// The device, its family or its member is revoked (`revoked`, `credentials_revoked`).
    CredentialsRevoked,
    /// The first token of this device was claimed already (`conflict`, `already_answered`).
    AlreadyAnswered,
    /// There is no such account (`not_found`, `no_such_account`).
    NoSuchAccount,
    /// There is no such member in this account (`not_found`, `no_such_member`).
    NoSuchMember,
    /// The member is not active: removed, suspended, or never joined (`forbidden`,
    /// `member_not_active`).
    MemberNotActive,
    /// The member is an app principal: it has no devices (`forbidden`, `not_a_person`).
    NotAPerson,
    /// A quorum enrollment or a removal by a stranger needs the quorum of admins the team log
    /// verified (`forbidden`, `quorum_not_met`).
    QuorumNotMet,
    /// The account's policy does not allow this way to approve a device (`forbidden`,
    /// `approval_not_allowed`): a quorum enrollment where `device_approval` is `self`.
    ApprovalNotAllowed,
    /// The key proof of the new device does not verify (`forbidden`, `bad_proof`).
    BadProof,
    /// The keys the approving entry names are not the keys the new device registered
    /// (`forbidden`, `keys_differ`).
    KeysDiffer,
    /// A family with this id exists already (`conflict`, `family_exists`).
    FamilyExists,
}

impl Refusal for DeviceRefusal {
    fn code(&self) -> Code {
        match self {
            DeviceRefusal::NotYourDevice
            | DeviceRefusal::RecoveryEvidence
            | DeviceRefusal::NotActive
            | DeviceRefusal::MemberNotActive
            | DeviceRefusal::NotAPerson
            | DeviceRefusal::QuorumNotMet
            | DeviceRefusal::ApprovalNotAllowed
            | DeviceRefusal::BadProof
            | DeviceRefusal::KeysDiffer => Code::Forbidden,
            DeviceRefusal::DevicesFull => Code::QuotaExceeded,
            DeviceRefusal::TooManyPending | DeviceRefusal::DevicePending { .. } => Code::RetryAfter,
            DeviceRefusal::DeviceExists
            | DeviceRefusal::AlreadyAnswered
            | DeviceRefusal::FamilyExists => Code::Conflict,
            DeviceRefusal::NoSuchDevice
            | DeviceRefusal::NoSuchAccount
            | DeviceRefusal::NoSuchMember => Code::NotFound,
            DeviceRefusal::CredentialsRevoked => Code::Revoked,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            DeviceRefusal::NotYourDevice => "not_your_device",
            DeviceRefusal::RecoveryEvidence => "recovery_evidence",
            DeviceRefusal::NotActive => "not_active",
            DeviceRefusal::DevicesFull => "devices_full",
            DeviceRefusal::TooManyPending => "too_many_pending",
            DeviceRefusal::DevicePending { .. } => "device_pending",
            DeviceRefusal::DeviceExists => "device_exists",
            DeviceRefusal::NoSuchDevice => "no_such_device",
            DeviceRefusal::CredentialsRevoked => "credentials_revoked",
            DeviceRefusal::AlreadyAnswered => "already_answered",
            DeviceRefusal::NoSuchAccount => "no_such_account",
            DeviceRefusal::NoSuchMember => "no_such_member",
            DeviceRefusal::MemberNotActive => "member_not_active",
            DeviceRefusal::NotAPerson => "not_a_person",
            DeviceRefusal::QuorumNotMet => "quorum_not_met",
            DeviceRefusal::ApprovalNotAllowed => "approval_not_allowed",
            DeviceRefusal::BadProof => "bad_proof",
            DeviceRefusal::KeysDiffer => "keys_differ",
            DeviceRefusal::FamilyExists => "family_exists",
        }
    }

    /// Every refusal of this module changes nothing and consumes nothing: the proof or the
    /// approving entry may be presented again.
    fn spent_nothing(&self) -> bool {
        true
    }
}
