//! Strong customer authentication on a plan (PSD2 SCA, 3-D Secure).
//!
//! Three things live here. The one setting that asks the card issuer for a second factor. The
//! answer the payer's app gets when a renewal needs the payer again. The unpaid clock the app's
//! banner reads.
//!
//! The first payment of a card is made with the payer present. The provider's hosted page runs
//! 3-D Secure. A renewal is made without the payer, on the card the first payment saved. The
//! issuer may still ask for a confirmation then. Stripe calls this `authentication_required`.
//!
//! The token server does not keep this state. The provider holds it. The app asks, the server
//! reads the provider and answers with the provider's own page. The payer confirms there. No
//! e-mail is involved. The payer side stores none (D37).
//!
//! The unpaid clock does not change. A month that is not paid ends the period. Fourteen days
//! later the drive is read-only. It stays read-only until somebody pays: no date closes it. Only
//! the operator closes it, by hand, when he moves its files to an offline copy. A confirmation
//! made at any time pays the month like any payment.
//!
//! [`Standing::Locked`] and [`Banner::days_to_lock`] count to a lock on day 104. Only the pages of
//! the first AzDrive and their token server have one, and both types go with those pages.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::renewal::{READ_ONLY_SECS, WRITABLE_GRACE_SECS};
use crate::Rfc3339;

/// What card checkouts ask the issuer for. It is Stripe's
/// `payment_method_options[card][request_three_d_secure]`, read 2026-12-09 at
/// <https://docs.stripe.com/payments/3d-secure/authentication-flow>.
///
/// - `automatic`: Stripe's own rules decide when to ask. This is the default.
/// - `any`: 3-D Secure is requested. The issuer may let the payment through without a prompt.
/// - `challenge`: 3-D Secure is requested with a preference for an active challenge. The payer
///   really answers a second factor. The issuer still has the last word.
///
/// The owner wants two factors on every card payment the issuer supports. So this is `challenge`.
///
/// The trade-off in one line: more challenges and some lost checkouts, for fewer fraud losses and
/// the liability shift of an authenticated payment.
///
/// This is the one value. The token server's card checkouts and the sandbox's tests read it.
/// Change it here and nowhere else.
pub const CARD_3DS_REQUEST: &str = "challenge";

/// The values Stripe documents for the option, in the order of the documentation.
pub static CARD_3DS_VALUES: [&str; 3] = ["automatic", "any", "challenge"];

/// The form field a card checkout carries [`CARD_3DS_REQUEST`] in.
pub const CARD_3DS_FIELD: &str = "payment_method_options[card][request_three_d_secure]";

/// Why the app has to ask the payer for something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// The issuer wants the payer to confirm the payment (3-D Secure) that a renewal tried
    /// without the payer.
    AuthenticationRequired,
    /// A kind a newer token server sends: the app shows the generic text and the button.
    #[serde(other)]
    Unknown,
}

/// A link to the provider's own page. It is a secret of the payer. Whoever holds it can open that
/// invoice. So `Debug` never shows it and the app never logs it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PageUrl(String);

impl PageUrl {
    /// The link as the token server sent it.
    #[must_use]
    pub fn new(url: impl Into<String>) -> PageUrl {
        PageUrl(url.into())
    }

    /// The link, to open it. Nothing else should read it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PageUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PageUrl(<hidden>)")
    }
}

/// The answer to `POST /v1/checkout/{id}/action {"issue_key"}`: does the plan wait for its payer?
/// Only the app that holds the checkout's issue key may ask. The cancel button works the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ActionAnswer {
    /// Nothing waits for the payer.
    #[serde(rename = "none")]
    Nothing,
    /// The payer has to confirm a month. `since` is the day it was asked. The server tells days
    /// only. `url` is the provider's own page where the payer confirms. The server reads it from
    /// the provider at each question, so it is current.
    NeedsConfirmation {
        kind: ActionKind,
        since: Rfc3339,
        url: PageUrl,
    },
    /// The plan has ended, at the provider or by the payer. There is nothing to confirm. The
    /// payer renews instead.
    PlanEnded,
    /// A status a newer token server sends. The app asks again later and tells the payer to
    /// update it.
    #[serde(other)]
    Unknown,
}

impl ActionAnswer {
    /// Whether the app shows the banner and the button.
    #[must_use]
    pub fn needs_payer(&self) -> bool {
        matches!(self, ActionAnswer::NeedsConfirmation { .. })
    }
}

/// How the token server refuses the question: the `error` of its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum ActionRefusal {
    /// The request names no issue key (400).
    IssueKeyRequired,
    /// Not this checkout's issue key (403).
    IssueKeyWrong,
    /// No such checkout (404).
    NoSuchCheckout,
    /// A prepaid checkout has no renewals (409).
    NotRecurring,
    /// The provider did not answer: nothing changed, ask again (502).
    ProviderUnavailable,
    /// A refusal a newer token server sends.
    #[serde(other)]
    Unknown,
}

impl ActionRefusal {
    /// Every variant, in the order above.
    pub const ALL: [ActionRefusal; 6] = [
        ActionRefusal::IssueKeyRequired,
        ActionRefusal::IssueKeyWrong,
        ActionRefusal::NoSuchCheckout,
        ActionRefusal::NotRecurring,
        ActionRefusal::ProviderUnavailable,
        ActionRefusal::Unknown,
    ];

    /// The `error` word.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            ActionRefusal::IssueKeyRequired => "issue_key_required",
            ActionRefusal::IssueKeyWrong => "issue_key_wrong",
            ActionRefusal::NoSuchCheckout => "no_such_checkout",
            ActionRefusal::NotRecurring => "not_recurring",
            ActionRefusal::ProviderUnavailable => "provider_unavailable",
            ActionRefusal::Unknown => "unknown",
        }
    }

    /// The refusal the word `code` names; `None` for one this build does not know.
    #[must_use]
    pub fn parse(code: &str) -> Option<ActionRefusal> {
        let code = code.trim();
        ActionRefusal::ALL
            .into_iter()
            .find(|r| *r != ActionRefusal::Unknown && r.as_str() == code)
    }

    /// The HTTP status the token server answers it with.
    #[must_use]
    pub fn status(&self) -> u16 {
        match self {
            ActionRefusal::IssueKeyRequired => 400,
            ActionRefusal::IssueKeyWrong => 403,
            ActionRefusal::NoSuchCheckout => 404,
            ActionRefusal::NotRecurring => 409,
            ActionRefusal::ProviderUnavailable => 502,
            ActionRefusal::Unknown => 500,
        }
    }

    /// Whether the same question may work when asked again unchanged.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, ActionRefusal::ProviderUnavailable)
    }
}

impl fmt::Display for ActionRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a drive stands on the unpaid clock. The clock is the contract's. The period ends.
/// [`WRITABLE_GRACE_SECS`] later the drive is read-only. At the token server of the first AzDrive
/// it is locked [`READ_ONLY_SECS`] after that. An account in the registry has no such day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    /// The paid period runs until `until` (seconds since 1970).
    Running { until: i64 },
    /// The period is over. The drive is writable until `read_only_at`, locked at `locked_at`.
    Writable { read_only_at: i64, locked_at: i64 },
    /// Read-only until `locked_at`.
    ReadOnly { locked_at: i64 },
    /// Locked and archived since `since`. A payment brings it back to its owner.
    Locked { since: i64 },
}

/// The standing of a drive paid until `period_until` at `now` (both seconds since 1970). The
/// instants belong to the later state: at the period's end the drive is `Writable`.
#[must_use]
pub fn standing(period_until: i64, now: i64) -> Standing {
    let read_only_at = period_until.saturating_add(WRITABLE_GRACE_SECS);
    let locked_at = read_only_at.saturating_add(READ_ONLY_SECS);
    if now < period_until {
        Standing::Running {
            until: period_until,
        }
    } else if now < read_only_at {
        Standing::Writable {
            read_only_at,
            locked_at,
        }
    } else if now < locked_at {
        Standing::ReadOnly { locked_at }
    } else {
        Standing::Locked { since: locked_at }
    }
}

/// How loud the banner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Urgency {
    /// The period still runs: confirm to keep the next month.
    Notice,
    /// The period is over, the drive still takes writes.
    Warning,
    /// The drive is read-only.
    Alarm,
    /// The drive is locked: the confirmation brings it back after the owner proves it is theirs.
    Locked,
}

/// What the app shows for a plan that waits for its payer. It is worked out from the drive's own
/// period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Banner {
    pub urgency: Urgency,
    /// Whole days until the drive turns read-only, when that is still ahead.
    pub days_to_read_only: Option<i64>,
    /// Whole days until the drive is locked, when that is still ahead.
    pub days_to_lock: Option<i64>,
}

/// Whole days from `now` to `at`, rounded up; 0 for the past.
fn days_until(at: i64, now: i64) -> i64 {
    let secs = at.saturating_sub(now);
    if secs <= 0 {
        0
    } else {
        secs.saturating_add(86_399) / 86_400
    }
}

/// The banner for a drive paid until `period_until` at `now`. `None` means the app does not know
/// the period yet, so it shows the plain notice. A waiting confirmation does not stretch the
/// clock.
#[must_use]
pub fn banner(period_until: Option<i64>, now: i64) -> Banner {
    let Some(until) = period_until else {
        return Banner {
            urgency: Urgency::Notice,
            days_to_read_only: None,
            days_to_lock: None,
        };
    };
    match standing(until, now) {
        Standing::Running { until } => Banner {
            urgency: Urgency::Notice,
            days_to_read_only: Some(days_until(until.saturating_add(WRITABLE_GRACE_SECS), now)),
            days_to_lock: Some(days_until(
                until
                    .saturating_add(WRITABLE_GRACE_SECS)
                    .saturating_add(READ_ONLY_SECS),
                now,
            )),
        },
        Standing::Writable {
            read_only_at,
            locked_at,
        } => Banner {
            urgency: Urgency::Warning,
            days_to_read_only: Some(days_until(read_only_at, now)),
            days_to_lock: Some(days_until(locked_at, now)),
        },
        Standing::ReadOnly { locked_at } => Banner {
            urgency: Urgency::Alarm,
            days_to_read_only: None,
            days_to_lock: Some(days_until(locked_at, now)),
        },
        Standing::Locked { .. } => Banner {
            urgency: Urgency::Locked,
            days_to_read_only: None,
            days_to_lock: None,
        },
    }
}
