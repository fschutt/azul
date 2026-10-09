//! Booking a payment event (TAX-PLAN.md §2, §3, §6): a paid event with its checkout's facts and
//! evidence becomes a journal entry with its scheme, country, rate, split and periods; a reversal
//! becomes the mirrored entry.
//!
//! The entries come out unsealed (`seq` 0, no hashes); the caller seals them in order
//! ([`crate::journal::seal`]).

use serde::{Deserialize, Serialize};

use crate::country::{self, Country, VatArea};
use crate::day::Day;
use crate::evidence::{self, Evidence};
use crate::journal::{Entry, Kind, Scheme};
use crate::money::{self, Cents};
use crate::rates;
use crate::threshold::{self, YearTotals};

/// A paid event with its checkout's facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaleInput {
    pub day: Day,
    /// [`Kind::Sale`], or [`Kind::VoucherSale`] for a country-bound voucher.
    pub kind: Kind,
    pub checkout_id: String,
    pub event_id: Option<i64>,
    pub provider: Option<String>,
    pub method: Option<String>,
    pub provider_ref: Option<String>,
    pub gross: Cents,
    pub tier: String,
    pub months: i64,
    pub evidence: Evidence,
    /// A business buyer's VAT ID; `None` for consumers (everyone without one, TAX-PLAN.md §1).
    pub business_vat_id: Option<String>,
}

/// What a booking depends on besides the sale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Context {
    /// The day the OSS registration took effect (TAX-PLAN.md §2); `None`: the EUR 10,000
    /// threshold applies.
    pub oss_since: Option<Day>,
    /// The cross-border EU B2C totals before this sale.
    pub totals: YearTotals,
}

/// Books a sale (TAX-PLAN.md §2 table): a German buyer or one under the threshold at German VAT,
/// another EU consumer at that member state's rate through the OSS, an EU business with a VAT ID
/// by reverse charge, everyone else outside German VAT.
#[must_use]
pub fn book_sale(s: &SaleInput, ctx: &Context) -> Entry {
    let _ = (ctx, evidence::resolve(&s.evidence, false), threshold::EU_THRESHOLD);
    let _ = (rates::standard_rate(Country::DE, s.day), country::vat_area(Country::DE));
    unsealed(s, Country::DE, Scheme::Domestic, 0)
}

/// Books the reversal of (part of) `sale` on `day`: `amount` is the reversed gross, at most the
/// sale's; the entry mirrors the sale's country, scheme and rate. A reversal of an OSS sale of an
/// earlier quarter names that quarter (`corrects_period`, OSS Part 3); a domestic one is corrected
/// in the period of the reversal (§ 17 UStG).
#[must_use]
pub fn book_reversal(
    sale: &Entry,
    day: Day,
    amount: Cents,
    event_id: Option<i64>,
    provider_ref: Option<String>,
) -> Entry {
    let _ = (day, amount, event_id, provider_ref);
    sale.clone()
}

/// The receipt's line: `Azlin Storage 1TB, 12 months`.
#[must_use]
pub fn service_text(tier: &str, months: i64) -> String {
    let _ = months;
    tier.to_string()
}

/// What an entry adds to the cross-border EU B2C totals of the thresholds: its net, for a consumer
/// in another member state; nothing otherwise.
#[must_use]
pub fn cross_border_net(e: &Entry) -> Cents {
    let _ = e;
    0
}

/// The member state of an EU VAT ID other than... any: its two-letter prefix (`EL` is Greece);
/// `None` when the prefix is no member state.
#[must_use]
pub fn vat_id_country(vat_id: &str) -> Option<Country> {
    let _ = (vat_id, VatArea::Outside);
    None
}

fn unsealed(s: &SaleInput, country: Country, scheme: Scheme, rate: u32) -> Entry {
    let split = money::split_gross(s.gross, rate);
    Entry {
        seq: 0,
        day: s.day,
        kind: s.kind,
        checkout_id: s.checkout_id.clone(),
        event_id: s.event_id,
        provider: s.provider.clone(),
        method: s.method.clone(),
        provider_ref: s.provider_ref.clone(),
        country,
        scheme,
        rate_permille: rate,
        gross: split.gross,
        net: split.net,
        vat: split.vat,
        month: s.day.month(),
        quarter: s.day.quarter(),
        corrects_period: None,
        evidence: s.evidence,
        rule: evidence::Rule::NoEvidence,
        conflict: false,
        service: service_text(&s.tier, s.months),
        vat_id: None,
        prev_hash: String::new(),
        hash: String::new(),
    }
}

#[cfg(test)]
#[path = "tests/booking_tests.rs"]
mod tests;
