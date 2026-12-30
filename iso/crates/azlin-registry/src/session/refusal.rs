//! Why a refresh is refused (planning/architecture.md section 2.5 "Status codes, each with one
//! class", section 5.11; DRIFT X-D-16 / D-10: the status table has no word for "pending" or "sign in at
//! the company", so a refusal carries a `reason` word beside its status; build unit S9, lane W1-S9b).
//!
//! Every refusal has a [`Code`] (a status of the plan's table: it gives the class, the client's
//! reaction) and a stable reason word ([`RefusalWord`], azlin-regbase's closed set that the client
//! crate reads too). The mapping, each row a test:
//!
//! | refusal | code | word |
//! |---|---|---|
//! | `Unauthorized` | `forbidden` | `unauthorized` |
//! | `CredentialsRevoked` | `revoked` | `credentials_revoked` |
//! | `DevicePending` | `retry_after` | `device_pending` |
//! | `AccountLocked` | `locked` | `account_locked` |
//! | `AccountBanned` | `locked` | `account_banned` |
//! | `ClientTooOld` | `client_too_old` | `client_too_old` |
//! | `SsoRequired` | `forbidden` | `sso_required` |
//! | `SsoStale` | `forbidden` | `sso_stale` |
//! | `AppExpired` | `revoked` | `app_expired` |
//! | `AppNotActive` | `revoked` | `app_not_active` |
//!
//! No refusal changes the registry. A device keeps its key and its number, and asks again when what stood
//! in the way is gone.

use azlin_regbase::{ClientVersion, DayStart, LeaderTime, RefusalWord};

use crate::apply::{Code, Refusal};

/// A refused refresh. It leaves the registry as it was.
///
/// Implements planning/architecture.md section 2.5 and section 1.4 rule 10 ("Every error has one
/// class").
///
/// Caller: `RefreshOutcome::Refused`; S9i's dispatcher answers with `code` and `word`, S9h's
/// decision table reads the word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshRefusal {
    /// The signature is not one of the key that is asked for. An unknown device, a device that was taken
    /// out, a device of another account and a recovery way that does not count (any more) hear the same.
    Unauthorized,
    /// The member is removed or suspended, or the key belongs to a suite that was withdrawn.
    CredentialsRevoked,
    /// The device is still in its enrollment hold (or not approved yet): it asks again after the hold.
    /// `hold_until` is the end of the hold, when the row has one.
    DevicePending {
        /// When the hold ends.
        hold_until: Option<LeaderTime>,
    },
    /// The account is locked or archived: no credentials until its owner gets it back. Or it is being erased,
    /// and then it does not come back.
    AccountLocked,
    /// The account is banned and the ban's grace is over.
    AccountBanned {
        /// The day the grace ended.
        until: DayStart,
    },
    /// The app is older than the account's minimum.
    ClientTooOld {
        /// The least version the account accepts.
        min: ClientVersion,
    },
    /// The account requires a single sign-on attestation and none came.
    SsoRequired,
    /// The single sign-on attestation is older than the policy allows.
    SsoStale,
    /// The app principal is past its expiry.
    AppExpired,
    /// The app principal is suspended or removed.
    AppNotActive,
}

impl RefreshRefusal {
    /// The machine word of the refusal: the closed set of azlin-regbase that both sides of the wire
    /// read.
    pub const fn word(&self) -> RefusalWord {
        match self {
            RefreshRefusal::Unauthorized => RefusalWord::Unauthorized,
            RefreshRefusal::CredentialsRevoked => RefusalWord::CredentialsRevoked,
            RefreshRefusal::DevicePending { .. } => RefusalWord::DevicePending,
            RefreshRefusal::AccountLocked => RefusalWord::AccountLocked,
            RefreshRefusal::AccountBanned { .. } => RefusalWord::AccountBanned,
            RefreshRefusal::ClientTooOld { .. } => RefusalWord::ClientTooOld,
            RefreshRefusal::SsoRequired => RefusalWord::SsoRequired,
            RefreshRefusal::SsoStale => RefusalWord::SsoStale,
            RefreshRefusal::AppExpired => RefusalWord::AppExpired,
            RefreshRefusal::AppNotActive => RefusalWord::AppNotActive,
        }
    }
}

/// The status and the word of a refusal: DRIFT X-DELTA-W1S9A-2 (the trait returns
/// the word as a string, [`RefreshRefusal::word`] is the typed one).
impl Refusal for RefreshRefusal {
    fn code(&self) -> Code {
        match self {
            RefreshRefusal::Unauthorized
            | RefreshRefusal::SsoRequired
            | RefreshRefusal::SsoStale => Code::Forbidden,
            RefreshRefusal::CredentialsRevoked
            | RefreshRefusal::AppExpired
            | RefreshRefusal::AppNotActive => Code::Revoked,
            RefreshRefusal::DevicePending { .. } => Code::RetryAfter,
            RefreshRefusal::AccountLocked | RefreshRefusal::AccountBanned { .. } => Code::Locked,
            RefreshRefusal::ClientTooOld { .. } => Code::ClientTooOld,
        }
    }

    fn reason(&self) -> &'static str {
        self.word().as_str()
    }

    /// Whoever asks shows a signature over this connection and nothing that can be used up.
    fn spent_nothing(&self) -> bool {
        true
    }
}
