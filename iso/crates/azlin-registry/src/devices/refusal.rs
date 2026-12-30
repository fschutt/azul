//! Why a new device may not ask, or why somebody cannot be taken out. A refusal changes nothing.

use crate::apply::{Code, Refusal};

/// Why it was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceRefusal {
    /// The word of the sign-in is about somebody else or about another device (`forbidden`, `nobody_vouches`).
    NobodyVouches,
    /// The person has as many devices as the policy allows (`quota_exceeded`, `devices_full`).
    DevicesFull,
    /// Other devices of the person wait already (`retry_after`, `too_many_pending`).
    TooManyPending,
    /// There is a device with this number, and it is not this one, or it is out (`conflict`, `device_exists`).
    DeviceExists,
    /// The person is out (`revoked`, `credentials_revoked`).
    CredentialsRevoked,
    /// There is no such account (`not_found`, `no_such_account`).
    NoSuchAccount,
    /// The account has no such member (`not_found`, `no_such_member`).
    NoSuchMember,
    /// The member is removed, suspended or has not joined yet (`forbidden`, `member_not_active`).
    MemberNotActive,
    /// The member is an app, and apps have no devices (`forbidden`, `not_a_person`).
    NotAPerson,
}

impl Refusal for DeviceRefusal {
    fn code(&self) -> Code {
        match self {
            DeviceRefusal::NobodyVouches
            | DeviceRefusal::MemberNotActive
            | DeviceRefusal::NotAPerson => Code::Forbidden,
            DeviceRefusal::DevicesFull => Code::QuotaExceeded,
            DeviceRefusal::TooManyPending => Code::RetryAfter,
            DeviceRefusal::DeviceExists => Code::Conflict,
            DeviceRefusal::NoSuchAccount | DeviceRefusal::NoSuchMember => Code::NotFound,
            DeviceRefusal::CredentialsRevoked => Code::Revoked,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            DeviceRefusal::NobodyVouches => "nobody_vouches",
            DeviceRefusal::DevicesFull => "devices_full",
            DeviceRefusal::TooManyPending => "too_many_pending",
            DeviceRefusal::DeviceExists => "device_exists",
            DeviceRefusal::CredentialsRevoked => "credentials_revoked",
            DeviceRefusal::NoSuchAccount => "no_such_account",
            DeviceRefusal::NoSuchMember => "no_such_member",
            DeviceRefusal::MemberNotActive => "member_not_active",
            DeviceRefusal::NotAPerson => "not_a_person",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}
