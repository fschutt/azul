//! Withdrawing from an order within its first days (§ 355 BGB), with the button of § 356a BGB: the days, the amount that
//! goes back, and the messages. One rule for the app that shows the button and the token server that books the
//! declaration, so they cannot disagree about the last day.
//!
//! - `POST /v1/checkout/{id}/withdrawal` `{"issue_key"}` ([`WithdrawalView`]): what the page shows before anything is
//!   declared, or the withdrawal that was declared.
//! - `POST /v1/checkout/{id}/withdraw` [`WithdrawalRequest`]: the declaration. It is received the moment the server has
//!   written it down, whatever a payment provider answers later. Declared twice, it is the first one: same date, same
//!   time.
//!
//! Nothing here knows a drive: the withdrawal ends the payment side of an order. The drive goes the way of every drive
//! that is not paid for: read-only after its paid time, then kept offline and locked. It is not erased for that.

use serde::{Deserialize, Serialize};

use crate::{Cents, CheckoutId, Rfc3339};

/// The days a person may withdraw, the day of the order not counted (§ 355 (2), § 187 (1), § 188 (1) BGB).
pub const WITHDRAWAL_DAYS: i64 = 14;

/// The days the server still takes a withdrawal after [`withdrawal_last_day`]. The last day moves behind public holidays
/// (§ 193 BGB), which differ by country and state and are not known here; it is the day where the person is, and the
/// server knows only its own; four days of holidays and one of time zones cover both. A withdrawal that is a day late
/// costs little, one refused wrongly breaks the law.
pub const WITHDRAWAL_GRACE_DAYS: i64 = 5;

/// The days a refund may take after the declaration (§ 357 (1) BGB).
pub const WITHDRAWAL_REFUND_DAYS: i64 = 14;

/// The longest name a declaration carries, in characters.
pub const WITHDRAWAL_NAME_MAX: usize = 120;

/// What a withdrawal code starts with: printed on the receipt, typed on the web page by somebody without the app.
pub const WITHDRAWAL_CODE_PREFIX: &str = "AZW1-";

const DAY: i64 = 86_400;

/// The last day of the right to withdraw, as a count of days since 1970, for an order made on day `ordered`: fourteen
/// days later, moved behind a weekend.
#[must_use]
pub const fn withdrawal_last_day(ordered: i64) -> i64 {
    let day = ordered.saturating_add(WITHDRAWAL_DAYS);
    // 1970-01-01 was a Thursday; 0 is Sunday.
    match day.saturating_add(4).rem_euclid(7) {
        6 => day.saturating_add(2),
        0 => day.saturating_add(1),
        _ => day,
    }
}

/// Whether a withdrawal that arrives at `now` (seconds since 1970) is in time for an order made on day `ordered`.
#[must_use]
pub const fn withdrawal_in_time(ordered: i64, now: i64) -> bool {
    now.div_euclid(DAY) <= withdrawal_last_day(ordered).saturating_add(WITHDRAWAL_GRACE_DAYS)
}

/// How much of an order's time was used when it was withdrawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaysUsed {
    /// Whole days, those of a free month left out.
    pub used: u32,
    /// The days the order pays for.
    pub of: u32,
}

impl DaysUsed {
    /// The days used at `now` of an order that pays for `paid_days` from day `from` on, the first `free_days` free.
    #[must_use]
    pub fn at(from: i64, free_days: u32, paid_days: u32, now: i64) -> DaysUsed {
        let since = now.div_euclid(DAY).saturating_sub(from).saturating_sub(i64::from(free_days));
        DaysUsed { used: u32::try_from(since.max(0)).unwrap_or(u32::MAX).min(paid_days), of: paid_days }
    }

    /// What the used days cost of `paid`, rounded down to the smallest unit of its currency: the rest goes back, so a
    /// rounding never costs the customer.
    #[must_use]
    pub fn value(self, paid: &Cents) -> Cents {
        let amount = if self.of == 0 {
            0
        } else {
            let part = u128::from(paid.amount) * u128::from(self.used.min(self.of)) / u128::from(self.of);
            u64::try_from(part).unwrap_or(paid.amount)
        };
        Cents { amount, currency: paid.currency.clone() }
    }
}

/// A declaration of withdrawal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalRequest {
    /// The order's key: only the app that has the drive holds it.
    pub issue_key: String,
    /// Who withdraws, where the server asks for it ([`WithdrawalView::name_asked`]). It stands in the confirmation and in
    /// the operator's case of this payment, never on the side of the drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl std::fmt::Debug for WithdrawalRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WithdrawalRequest").field("name", &self.name.as_ref().map(|_| "<given>")).finish_non_exhaustive()
    }
}

/// The name of a declaration as it is kept: one line, no control characters, at most [`WITHDRAWAL_NAME_MAX`] characters;
/// `None` when nothing is left.
#[must_use]
pub fn withdrawal_name(text: &str) -> Option<String> {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = line.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(WITHDRAWAL_NAME_MAX).collect();
    (!name.is_empty()).then_some(name)
}

/// An order as its withdrawal page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalView {
    pub checkout_id: CheckoutId,
    /// The tier that was ordered: `1TB`.
    pub tier: String,
    pub months: u32,
    pub ordered_at: Rfc3339,
    /// The last day of the right to withdraw ([`withdrawal_last_day`]).
    pub last_day: Rfc3339,
    /// Whether it can still be withdrawn: a day or two after `last_day` it can.
    pub open: bool,
    /// The page asks for a name.
    pub name_asked: bool,
    /// What was paid so far.
    pub paid: Cents,
    /// What goes back when it is withdrawn now, or what went back when it was.
    pub refund: Cents,
    pub days: DaysUsed,
    /// The code for the web page, for somebody who does not have the app any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The withdrawal, once it was declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<WithdrawalReceipt>,
}

/// The receipt of a declaration: what § 356a (4) BGB asks the confirmation to say.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalReceipt {
    /// Date and time it was received.
    pub received_at: Rfc3339,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The day the refund is made by at the latest.
    pub refund_by: Rfc3339,
}

impl std::fmt::Debug for WithdrawalReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WithdrawalReceipt")
            .field("received_at", &self.received_at)
            .field("name", &self.name.as_ref().map(|_| "<given>"))
            .field("refund_by", &self.refund_by)
            .finish()
    }
}

/// Why a withdrawal is not taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum WithdrawalRefusal {
    /// The time is over since `last_day`; a monthly plan can still be cancelled.
    WithdrawalOver { last_day: Rfc3339 },
    /// The page asks for a name, and none came.
    NameRequired,
    /// Not this order's key, or a code that is not one of this server.
    IssueKeyWrong,
    NoSuchCheckout,
    /// A refusal this build does not know.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
#[path = "withdrawal_test.rs"]
mod withdrawal_test;
