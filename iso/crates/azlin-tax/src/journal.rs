//! The journal (TAX-PLAN.md §11, §13): one entry per tax-relevant payment event, append-only and
//! hash-chained, so that `finance journal --verify` proves no entry was changed, removed, inserted
//! or reordered since it was booked (§ 146 (4) AO: no change may hide the original content).
//!
//! An entry holds country codes, amounts, the rate, days and provider references only (D37).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::country::Country;
use crate::day::{Day, Month, Quarter};
use crate::evidence::{Evidence, Rule};
use crate::money::Cents;

/// The `prev_hash` of the first entry.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What an entry books.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A payment (a prepaid period, or one period of a recurring plan).
    Sale,
    /// A SEPA return, a chargeback, a refund or a withdrawal's refund: a negative entry.
    Reversal,
    /// A country-bound voucher sold (TAX-PLAN.md §6).
    VoucherSale,
}

impl Kind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        ""
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Kind> {
        let _ = s;
        None
    }
}

/// Which return a booking belongs to (TAX-PLAN.md §2, §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    /// German VAT in the UStVA: German consumers, and EU consumers while the threshold applies.
    Domestic,
    /// The buyer's member state's VAT, through the OSS (in the UStVA's Kz 45 as not taxable here).
    Oss,
    /// A consumer outside the EU VAT area: not taxable in Germany (Kz 45).
    NonEu,
    /// An EU business with a VAT ID: reverse charge (Kz 21, the ZM).
    ReverseCharge,
}

impl Scheme {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        ""
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Scheme> {
        let _ = s;
        None
    }
}

/// One booking (`tax_journal`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// 1, 2, 3 ... without gaps.
    pub seq: i64,
    /// The payment's (or reversal's) UTC day (TAX-PLAN.md §6).
    pub day: Day,
    pub kind: Kind,
    pub checkout_id: String,
    /// The `payment_events` row it books (each at most once).
    pub event_id: Option<i64>,
    pub provider: Option<String>,
    pub method: Option<String>,
    pub provider_ref: Option<String>,
    /// The country whose rules decided the booking: the buyer's (for a reverse charge the VAT
    /// ID's).
    pub country: Country,
    pub scheme: Scheme,
    pub rate_permille: u32,
    pub gross: Cents,
    pub net: Cents,
    pub vat: Cents,
    pub month: Month,
    pub quarter: Quarter,
    /// A reversal of an OSS sale of an earlier quarter: that quarter (OSS Part 3).
    pub corrects_period: Option<Quarter>,
    pub evidence: Evidence,
    pub rule: Rule,
    pub conflict: bool,
    /// The receipt's line, `Azlin Storage 1TB, 12 months`.
    pub service: String,
    /// A business buyer's VAT ID (reverse charge only; never stored for consumers).
    pub vat_id: Option<String>,
    pub prev_hash: String,
    pub hash: String,
}

impl Entry {
    /// The bytes the hash covers: every field but the two hashes, in a fixed order, version-tagged.
    #[must_use]
    pub fn canonical(&self) -> String {
        String::new()
    }

    /// SHA-256 over `prev_hash`, a record separator and [`Entry::canonical`], lowercase hex.
    #[must_use]
    pub fn compute_hash(&self) -> String {
        String::new()
    }
}

/// `entry` as the journal's entry `seq` after the entry whose hash is `prev_hash`.
#[must_use]
pub fn seal(entry: Entry, seq: i64, prev_hash: &str) -> Entry {
    let _ = (seq, prev_hash);
    entry
}

/// Why a journal does not verify.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChainError {
    /// Entry `found` stands where `expected` should: an entry removed, inserted or moved.
    Gap { expected: i64, found: i64 },
    /// Entry `seq` does not point to its predecessor's hash.
    BadLink { seq: i64 },
    /// Entry `seq`'s content does not match its hash: the entry was changed.
    BadHash { seq: i64 },
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChainError::Gap { expected, found } => {
                write!(f, "entry {found} stands where entry {expected} should")
            }
            ChainError::BadLink { seq } => write!(f, "entry {seq} does not follow its predecessor"),
            ChainError::BadHash { seq } => write!(f, "entry {seq} was changed after it was booked"),
        }
    }
}

/// Verifies the whole journal (from entry 1 and [`GENESIS`]); the number of entries checked.
pub fn verify(entries: &[Entry]) -> Result<usize, ChainError> {
    verify_from(entries, 1, GENESIS)
}

/// Verifies `entries`, the first of which must be entry `first_seq` following the entry whose hash
/// is `prev_hash` (a window of the journal).
pub fn verify_from(
    entries: &[Entry],
    first_seq: i64,
    prev_hash: &str,
) -> Result<usize, ChainError> {
    let _ = (entries, first_seq, prev_hash);
    Ok(0)
}

#[cfg(test)]
#[path = "tests/journal_tests.rs"]
mod tests;
