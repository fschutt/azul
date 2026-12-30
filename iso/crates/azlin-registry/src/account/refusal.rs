//! The refusals and the answers of the account module (planning/architecture.md section 2.5 "status
//! codes", section 1.4 rule 10 "every error has one class"; build unit S9, lane W1-S9d).
//!
//! A request of this module ends in one of three ways, and each is a value, never an error:
//!
//! - [`AccountOutcome::Done`]: the request was applied (or was a repeat that changed nothing: the
//!   reply says which, see [`AccountWrite`]);
//! - [`AccountOutcome::Stale`]: the request is older than what the registry holds (a lower
//!   entitlement version, a replayed operator row) and changed nothing; it says what the registry
//!   holds, so the sender can go past it (the payments service fast-forwards its version);
//! - [`AccountOutcome::Refused`]: the request is wrong; the refusal has a status code of the table
//!   of section 2.5 and a machine word, and nothing was spent.
//!
//! An `Err` of an apply function is an infrastructure failure (a store that did not answer) or a
//! broken invariant, never one of these (`ApplyError`).
//!
//! The statuses are the ones this module's brief names; `locked` and `quota_exceeded` are the
//! nodes' answers to a WRITE and are never a refusal of this module (S9D-21).

use azlin_regbase::AccountId;

use crate::apply::{Applied, Code, Refusal};
use crate::rows::{AccountRow, AccountState, Holds};

/// Why the account module refuses a request: one variant per refusal, each with a status code of
/// section 2.5 and a machine word that is unique within the module. A refusal spends nothing.
///
/// Implements planning/architecture.md section 2.5 and section 1.4 rule 10.
///
/// Caller: `apply_entitlement`, `apply_operator`, `apply_key_revocation`, `apply_delete`; S9i maps
/// it to the answer (`code`, `reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountRefusal {
    /// The entitlement does not verify (a bad signature, an unknown key, a key outside its window,
    /// a revoked key, bytes that do not decode): `forbidden`, `bad_entitlement`.
    BadEntitlement,
    /// The entitlement's signature verifies but its payments key is REVOKED from the day the
    /// entitlement was issued (a stolen key back-dating a plan): `forbidden`, `key_revoked`. An ALARM
    /// of azlin-creds (`EntitlementError::Revoked`): a word of its own, so the dispatcher counts it and
    /// the operator is told (X-D-11, decision D-W1S9E3).
    KeyRevoked,
    /// The signed facts name another account than the command: `bad_request`, `wrong_account`.
    WrongAccount,
    /// The entitlement was issued on a day that has not begun (more than one day ahead of the
    /// leader's stamp), or an order of the operator has such a day or such a number: `bad_request`, `issued_in_the_future`.
    IssuedInTheFuture,
    /// Two entitlements of one version that say different things: `conflict`, `entitlement_conflict`. The
    /// payments service answers it with the next version.
    EntitlementConflict,
    /// The operator row does not verify: `forbidden`, `bad_operator_row`.
    BadOperatorRow,
    /// A ban's grace is longer than the longest grace: `bad_request`, `grace_too_long`.
    GraceTooLong,
    /// A ban's grace ends no later than on the day on which it was signed: `bad_request`, `ban_in_the_past`.
    BanInThePast,
    /// There is no such account: `not_found`, `no_such_account`.
    NoSuchAccount,
    /// A key revocation row names a key that is in no payments window of the stored anchors, or that this
    /// metadata group does not have: `not_found`, `no_such_key`.
    NoSuchKey,
    /// A deletion is cancelled on an account that is not being deleted: `conflict`, `not_deleting`.
    NotDeleting,
    /// An archive mark on an account that somebody pays for, or that is being deleted: `conflict`, `still_paid` (DRIFT
    /// X-DELTA-W1S9D-9: the brief says `Conflict` and names no word).
    StillPaid,
    /// A deletion is requested on an account that carries a ban: `conflict`, `account_banned`
    /// (DRIFT X-DELTA-W1S9D-8: a ban holds the account, section 5.17 keeps what a legal obligation
    /// keeps).
    AccountBanned,
    /// The entitlement would make a business a team or a team a family: `conflict`, `kind_goes_down`. A next
    /// version would say the same, so the payments service tells its operator.
    KindGoesDown,
    /// The secret of the invitation is the right one, and another account has got the plan: `conflict`,
    /// `invitation_used`.
    InvitationUsed,
    /// The last day of the invitation is over: `conflict`, `invitation_over`.
    InvitationOver,
    /// The account was erased: `conflict`, `erased`. No paper brings it back, so the payments service sends no
    /// other one and tells its operator.
    Erased,
    /// The operator says that an account goes once more, and the journal of deletions has no line for it, or
    /// one with another day: `conflict`, `not_erased`. An account that was never erased goes by the order in its
    /// own team log only.
    NotErased,
    /// The operator blocks a link, and the account has none with this id: `not_found`, `no_such_link`.
    NoSuchLink,
}

impl AccountRefusal {
    /// Every refusal, in declaration order.
    pub const ALL: [AccountRefusal; 19] = [
        AccountRefusal::BadEntitlement,
        AccountRefusal::KeyRevoked,
        AccountRefusal::WrongAccount,
        AccountRefusal::IssuedInTheFuture,
        AccountRefusal::EntitlementConflict,
        AccountRefusal::BadOperatorRow,
        AccountRefusal::GraceTooLong,
        AccountRefusal::BanInThePast,
        AccountRefusal::NoSuchAccount,
        AccountRefusal::NoSuchKey,
        AccountRefusal::NotDeleting,
        AccountRefusal::StillPaid,
        AccountRefusal::AccountBanned,
        AccountRefusal::KindGoesDown,
        AccountRefusal::InvitationUsed,
        AccountRefusal::InvitationOver,
        AccountRefusal::Erased,
        AccountRefusal::NotErased,
        AccountRefusal::NoSuchLink,
    ];
}

impl Refusal for AccountRefusal {
    fn code(&self) -> Code {
        match self {
            AccountRefusal::BadEntitlement
            | AccountRefusal::KeyRevoked
            | AccountRefusal::BadOperatorRow => Code::Forbidden,
            AccountRefusal::WrongAccount
            | AccountRefusal::IssuedInTheFuture
            | AccountRefusal::GraceTooLong
            | AccountRefusal::BanInThePast => Code::BadRequest,
            AccountRefusal::EntitlementConflict
            | AccountRefusal::NotDeleting
            | AccountRefusal::StillPaid
            | AccountRefusal::AccountBanned
            | AccountRefusal::KindGoesDown
            | AccountRefusal::InvitationUsed
            | AccountRefusal::InvitationOver
            | AccountRefusal::Erased
            | AccountRefusal::NotErased => Code::Conflict,
            AccountRefusal::NoSuchAccount
            | AccountRefusal::NoSuchKey
            | AccountRefusal::NoSuchLink => Code::NotFound,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            AccountRefusal::BadEntitlement => "bad_entitlement",
            AccountRefusal::KeyRevoked => "key_revoked",
            AccountRefusal::WrongAccount => "wrong_account",
            AccountRefusal::IssuedInTheFuture => "issued_in_the_future",
            AccountRefusal::EntitlementConflict => "entitlement_conflict",
            AccountRefusal::BadOperatorRow => "bad_operator_row",
            AccountRefusal::GraceTooLong => "grace_too_long",
            AccountRefusal::BanInThePast => "ban_in_the_past",
            AccountRefusal::NoSuchAccount => "no_such_account",
            AccountRefusal::NoSuchKey => "no_such_key",
            AccountRefusal::NotDeleting => "not_deleting",
            AccountRefusal::StillPaid => "still_paid",
            AccountRefusal::AccountBanned => "account_banned",
            AccountRefusal::KindGoesDown => "kind_goes_down",
            AccountRefusal::InvitationUsed => "invitation_used",
            AccountRefusal::InvitationOver => "invitation_over",
            AccountRefusal::Erased => "erased",
            AccountRefusal::NotErased => "not_erased",
            AccountRefusal::NoSuchLink => "no_such_link",
        }
    }

    /// Every refusal of this module spent nothing: no token and no proof. Only a signed row of the operator
    /// has used its number up, and the next one has a higher number anyway.
    fn spent_nothing(&self) -> bool {
        true
    }
}

/// What an applied request did to the account's row.
///
/// Caller: `AccountReply::write`; the payments service reads `Created`, `Updated` and `Unchanged`
/// all as "the registry holds this entitlement".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountWrite {
    /// The request made the account.
    Created,
    /// The request changed the account's row.
    Updated,
    /// The request was a repeat or a no-op: at most the number of a row of the operator was written.
    Unchanged,
}

/// The reply of an applied request: the account, whether its row was written, and where the account
/// stands afterwards (the stored state and the reasons it takes no writes).
///
/// Implements planning/architecture.md section 5.3 (`reg_account.state`).
///
/// Caller: `AccountOutcome::Done`; S9i answers the requester with it, azctl shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountReply {
    /// The account.
    pub account: AccountId,
    /// What the request did to the row.
    pub write: AccountWrite,
    /// The stored state after the request.
    pub state: AccountState,
    /// The stored holds after the request.
    pub holds: Holds,
}

impl AccountReply {
    /// The reply for `row` as it stands after the request.
    pub fn of(row: &AccountRow, write: AccountWrite) -> AccountReply {
        AccountReply {
            account: row.account,
            write,
            state: row.state,
            holds: row.holds,
        }
    }
}

/// How a request of the account module ended (see the module documentation).
///
/// Caller: `apply_entitlement`, `apply_operator`, `apply_delete`; S9i (`dispatch`). A key revocation
/// row answers with its own `KeyRevocationOutcome`, which refuses with the same `AccountRefusal`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountOutcome {
    /// Applied, or a repeat that changed nothing.
    Done(AccountReply),
    /// Older than what the registry holds; nothing changed. `current` is the entitlement version or
    /// the operator sequence number the registry holds (DRIFT X-DELTA-W1S9D-2: the brief's `Stale`
    /// has no payload, the payments service needs the number to fast-forward).
    Stale {
        /// The version (entitlements) or the sequence number (operator rows) the registry holds.
        current: u64,
    },
    /// Refused. The account stays as it is; of a signed row of the operator it keeps the number.
    Refused(AccountRefusal),
}

/// A refusal as an apply's answer: no change, no event, no effect.
pub(crate) fn refused(refusal: AccountRefusal) -> Applied<AccountOutcome> {
    Applied::nothing(AccountOutcome::Refused(refusal))
}

/// A stale request as an apply's answer.
pub(crate) fn stale(current: u64) -> Applied<AccountOutcome> {
    Applied::nothing(AccountOutcome::Stale { current })
}

/// A request that changed nothing, as an apply's answer, with the account as it stands.
pub(crate) fn unchanged(row: &AccountRow) -> Applied<AccountOutcome> {
    Applied::nothing(AccountOutcome::Done(AccountReply::of(
        row,
        AccountWrite::Unchanged,
    )))
}
