//! Why a refresh is refused (planning/architecture.md section 2.5 "Status codes, each with one
//! class", section 5.3 `reg_family`, section 5.11; DRIFT X-D-16 / D-10: the status table has no
//! word for "token reused" or "pending", so a refusal carries a `reason` word beside its status;
//! build unit S9, lane W1-S9b).
//!
//! Every refusal has a [`Code`] (a status of the plan's table: it gives the class, the client's
//! reaction), a stable reason word ([`RefusalWord`], azlin-regbase's closed set that the client
//! crate reads too) and whether the request SPENT its token. The mapping, each row a test:
//!
//! | refusal | code | word | token spent |
//! |---|---|---|---|
//! | `Unauthorized` | `forbidden` | `unauthorized` | no |
//! | `TokenReuse` | `revoked` | `token_reuse` | YES (the family is revoked) |
//! | `CredentialsRevoked` | `revoked` | `credentials_revoked` | no |
//! | `DevicePending` | `retry_after` | `device_pending` | no |
//! | `AccountLocked` | `locked` | `account_locked` | no |
//! | `AccountBanned` | `locked` | `account_banned` | no |
//! | `ClientTooOld` | `client_too_old` | `client_too_old` | no |
//! | `SsoRequired` | `forbidden` | `sso_required` | no |
//! | `SsoStale` | `forbidden` | `sso_stale` | no |
//! | `AppExpired` | `revoked` | `app_expired` | no |
//! | `AppNotActive` | `revoked` | `app_not_active` | no |

use azlin_regbase::{ClientVersion, DayStart, LeaderTime, RefusalWord};

use crate::apply::{Code, Refusal};

/// A refused refresh. A refusal that spent nothing leaves the registry as it was (the token is
/// presented again); the one that has effects, [`RefreshRefusal::TokenReuse`], revokes the family
/// and is an `Ok(Applied)` whose reply it is.
///
/// Implements planning/architecture.md section 2.5 and section 1.4 rule 10 ("Every error has one
/// class").
///
/// Caller: `RefreshOutcome::Refused`; S9i's dispatcher answers with `code` and `word`, S9h's
/// decision table reads the word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshRefusal {
    /// The token or proof is not one this device holds (an unknown family, a family of another
    /// account or device, a hash that is none of the family's, a bad key proof).
    Unauthorized,
    /// An old token was presented again: it leaked, and the family is revoked.
    TokenReuse,
    /// The family, the device or the member is revoked, removed or suspended, or the family ran
    /// out unused.
    CredentialsRevoked,
    /// The device is still in its enrollment hold (or not approved yet): its token is kept and is
    /// presented again after the hold. `hold_until` is the end of the hold, when the row has one.
    DevicePending {
        /// When the hold ends.
        hold_until: Option<LeaderTime>,
    },
    /// The account is locked or archived: no credentials until its owner gets it back.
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
            RefreshRefusal::TokenReuse => RefusalWord::TokenReuse,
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

/// The status, the word and the spent flag of a refusal: DRIFT X-DELTA-W1S9A-2 (the trait returns
/// the word as a string, [`RefreshRefusal::word`] is the typed one).
impl Refusal for RefreshRefusal {
    fn code(&self) -> Code {
        match self {
            RefreshRefusal::Unauthorized
            | RefreshRefusal::SsoRequired
            | RefreshRefusal::SsoStale => Code::Forbidden,
            RefreshRefusal::TokenReuse
            | RefreshRefusal::CredentialsRevoked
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

    /// Every refusal but a reuse spent nothing: the reuse revoked the family, so the token IS spent.
    fn spent_nothing(&self) -> bool {
        !matches!(self, RefreshRefusal::TokenReuse)
    }
}
