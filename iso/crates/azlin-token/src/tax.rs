//! The token server's part of Azlin's own VAT (iso/docs/TAX-PLAN.md §13, §15): the country
//! evidence of a checkout, the VAT the order screen shows, and the posting of payment events into
//! the append-only journal (`tick`). Payment side only, never joined with the drive side (D37):
//! country codes, amounts, rates, days and provider references.

use azlin_proto::args;
use azlin_proto::hrana::{Row, Value};
use azlin_tax::evidence::Evidence;
use azlin_tax::foreign::Policy;
use azlin_tax::journal::Entry;
use azlin_tax::Country;
use serde_json::{json, Value as Json};

use crate::Request;

/// The tax tables (`iso/schema/tax.sql`), applied after `control.sql`.
pub const TAX_SQL: &str = include_str!("../../../schema/tax.sql");

/// The settings key of the day the OSS registration took effect (`YYYY-MM-DD`, TAX-PLAN.md §2).
pub const OSS_SINCE: &str = "oss_since";

/// The settings key prefix of a country's checkout policy (`policy:CH` = `sell` | `block`).
pub const POLICY_PREFIX: &str = "policy:";

/// The journal's columns, in the order [`entry_args`] fills them.
pub const JOURNAL_COLUMNS: [&str; 25] = [
    "seq",
    "day",
    "kind",
    "checkout_id",
    "event_id",
    "provider",
    "method",
    "provider_ref",
    "country",
    "scheme",
    "rate_permille",
    "gross_cents",
    "net_cents",
    "vat_cents",
    "month",
    "quarter",
    "corrects_period",
    "evidence",
    "rule",
    "conflict",
    "service",
    "vat_id",
    "prev_hash",
    "hash",
    "booked_day",
];

/// What `POST /v1/checkout` learns before it stores the checkout.
#[derive(Debug, Clone)]
pub struct Provisional {
    pub evidence: Evidence,
    /// The booking the sale gets if the payment confirms this evidence.
    pub entry: Entry,
}

/// The declared country (the app's `country`, else its `vat_country`) and the request's IP
/// country (`CF-IPCountry`; Cloudflare's `XX` and `T1` mean unknown and Tor).
pub fn checkout_evidence(req: &Request, body: &Json) -> Evidence {
    let _ = (req, body);
    Evidence::default()
}

/// The fake provider's instrument country: the test IBAN's two letters (dev only).
pub fn mock_instrument(body: &Json) -> Option<Country> {
    let _ = body;
    None
}

/// The order screen's VAT: `POST /v1/checkout`'s `vat`.
pub fn vat_view(p: &Provisional) -> Json {
    let _ = p;
    json!({})
}

/// The values of a journal row, in [`JOURNAL_COLUMNS`] order.
pub fn entry_args(e: &Entry, booked_day: i64) -> Vec<Value> {
    let _ = (e, booked_day);
    args![]
}

/// A journal row as an entry; `None` when a column does not parse.
pub fn entry_of(r: Row<'_>) -> Option<Entry> {
    let _ = r;
    None
}

/// The first day of `year` and of the year after, as day numbers.
pub fn year_bounds(year: i64) -> (i64, i64) {
    let _ = year;
    (0, 0)
}

/// A country's checkout policy: the setting's value (`sell` | `block`), else the launch default
/// (TAX-PLAN.md §8).
pub fn policy_from(setting: Option<&str>, country: Country) -> Policy {
    let _ = (setting, country);
    Policy::Sell
}

#[cfg(test)]
#[path = "tests/tax_tests.rs"]
mod tests;
