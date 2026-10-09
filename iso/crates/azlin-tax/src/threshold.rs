//! The EU thresholds (TAX-PLAN.md §2, §3): EUR 10,000 for taxing cross-border sales to consumers
//! like domestic ones (§ 3a (5) sentences 3-5 UStG, Art. 59c VAT Directive), and EUR 100,000 for
//! the one-item evidence rule (Art. 24b second paragraph, Implementing Regulation 282/2011).
//!
//! Both count the same thing: our net (VAT-exclusive) electronically supplied services to consumers
//! in other member states, in the current and the preceding calendar year.

use serde::{Deserialize, Serialize};

use crate::money::Cents;

/// EUR 10,000.
pub const EU_THRESHOLD: Cents = 1_000_000;

/// EUR 100,000.
pub const ONE_ITEM_THRESHOLD: Cents = 10_000_000;

/// Net cross-border EU B2C supplies of the preceding and the current calendar year (before the sale
/// being booked).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct YearTotals {
    pub previous: Cents,
    pub current: Cents,
}

/// Whether a sale of `net` to a consumer in another member state is still taxed like a domestic
/// one: the threshold is not waived (`oss`: an OSS registration is in effect, which from 2027
/// counts as the waiver anyway), last year stayed at or under EUR 10,000, and this year does too
/// **including this sale**: the sale that crosses the line is taxed in the buyer's country
/// (TAX-PLAN.md §2, the cautious reading; §16 item 2).
#[must_use]
pub fn home_taxed(totals: &YearTotals, net: Cents, oss: bool) -> bool {
    !oss && totals.previous <= EU_THRESHOLD && totals.current + net <= EU_THRESHOLD
}

/// One third-party item may decide the country while neither year exceeds EUR 100,000.
#[must_use]
pub fn one_item_allowed(totals: &YearTotals) -> bool {
    totals.previous <= ONE_ITEM_THRESHOLD && totals.current <= ONE_ITEM_THRESHOLD
}

/// Where a year stands against a threshold (for `azctl finance summary`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThresholdStatus {
    pub name: &'static str,
    pub limit_cents: Cents,
    pub previous_cents: Cents,
    pub current_cents: Cents,
    /// `current / limit`.
    pub share: f64,
    /// Either year is over the limit.
    pub exceeded: bool,
}

/// The EUR 10,000 threshold's status.
#[must_use]
pub fn eu_status(totals: &YearTotals) -> ThresholdStatus {
    status("eu_10000", EU_THRESHOLD, totals)
}

/// The EUR 100,000 one-item rule's status.
#[must_use]
pub fn one_item_status(totals: &YearTotals) -> ThresholdStatus {
    status("one_item_100000", ONE_ITEM_THRESHOLD, totals)
}

fn status(name: &'static str, limit: Cents, totals: &YearTotals) -> ThresholdStatus {
    ThresholdStatus {
        name,
        limit_cents: limit,
        previous_cents: totals.previous,
        current_cents: totals.current,
        share: totals.current as f64 / limit as f64,
        exceeded: totals.previous > limit || totals.current > limit,
    }
}

#[cfg(test)]
#[path = "tests/threshold_tests.rs"]
mod tests;
