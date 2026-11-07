//! The journal (TAX-PLAN.md §11, §13): one entry per tax-relevant payment event, append-only and
//! hash-chained (§ 146 (4) AO: no change may hide the original content). `finance journal
//! --verify` proves that the entries the database returns are consistent with each other: no
//! number missing, each entry pointing to its predecessor, each hash matching its content. An edit
//! that is not rehashed from that entry on, a removal or an insert in the middle and a reordering
//! show. It does NOT prove that the tail was not cut, nor that the chain was not rebuilt by a
//! holder of a Turso write token: the hash is public (no key) and nothing outside the database
//! holds the head yet - the head hash of each filing, signed with the audit key and kept outside
//! Turso, is the open anchor (T2-15, X-DELTA-MONEY-APPS-10).
//!
//! An entry holds country codes, amounts, the rate, days and provider references only (D37). Its
//! amounts are euros; a sale charged in another currency keeps that amount too ([`Charged`]), and
//! its euros are what the provider settled it for.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    pub const ALL: [Kind; 3] = [Kind::Sale, Kind::Reversal, Kind::VoucherSale];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Sale => "sale",
            Kind::Reversal => "reversal",
            Kind::VoucherSale => "voucher_sale",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s.trim())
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
    /// A consumer in a jurisdiction outside the EU where we are registered: its VAT is in the
    /// price and owed there (Kz 45 here, like any sale outside the EU).
    Registered,
}

impl Scheme {
    pub const ALL: [Scheme; 5] = [
        Scheme::Domestic,
        Scheme::Oss,
        Scheme::NonEu,
        Scheme::ReverseCharge,
        Scheme::Registered,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Domestic => "domestic",
            Scheme::Oss => "oss",
            Scheme::NonEu => "non_eu",
            Scheme::ReverseCharge => "reverse_charge",
            Scheme::Registered => "registered",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Scheme> {
        Scheme::ALL.into_iter().find(|k| k.as_str() == s.trim())
    }
}

/// What the payer was charged, when that was not euros.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Charged {
    /// ISO 4217 (`PLN`).
    pub currency: String,
    /// The gross in that currency's minor unit, negative for a reversal: the receipt's amount.
    /// The VAT inside it is `money::split_gross(gross, rate_permille)`.
    pub gross: Cents,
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
    /// The euros of the books: the charged amount, or for a sale in another currency the euros its
    /// provider settled it for (its balance transaction, its payout). The returns convert
    /// [`Entry::charged`] by the law's rates instead (`fx::vat_view`).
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
    /// The amount and currency the payer was charged in, when not euros.
    #[serde(default)]
    pub charged: Option<Charged>,
    pub prev_hash: String,
    pub hash: String,
}

impl Entry {
    /// The bytes the hash covers: every field but the two hashes, in a fixed order, version-tagged.
    /// A euro entry has the layout every journal was booked with (v1); an entry charged in another
    /// currency adds its currency and amount (v2).
    #[must_use]
    pub fn canonical(&self) -> String {
        let opt = |o: &Option<String>| o.clone().unwrap_or_default();
        let opt_quarter = |q: Option<Quarter>| q.map(|q| q.to_string()).unwrap_or_default();
        let tag = if self.charged.is_some() {
            "azlin-tax-journal-v2"
        } else {
            "azlin-tax-journal-v1"
        };
        let mut fields = vec![
            tag.to_string(),
            self.seq.to_string(),
            self.day.to_string(),
            self.kind.as_str().to_string(),
            self.checkout_id.clone(),
            self.event_id.map(|e| e.to_string()).unwrap_or_default(),
            opt(&self.provider),
            opt(&self.method),
            opt(&self.provider_ref),
            self.country.to_string(),
            self.scheme.as_str().to_string(),
            self.rate_permille.to_string(),
            self.gross.to_string(),
            self.net.to_string(),
            self.vat.to_string(),
            self.month.to_string(),
            self.quarter.to_string(),
            opt_quarter(self.corrects_period),
            self.evidence.encode(),
            self.rule.as_str().to_string(),
            if self.conflict { "1" } else { "0" }.to_string(),
            self.service.clone(),
            opt(&self.vat_id),
        ];
        if let Some(c) = &self.charged {
            fields.push(c.currency.clone());
            fields.push(c.gross.to_string());
        }
        // the separators can't occur inside a field
        let fields: Vec<String> = fields
            .iter()
            .map(|f| f.replace(['\u{1e}', '\u{1f}'], " "))
            .collect();
        fields.join("\u{1f}")
    }

    /// SHA-256 over `prev_hash`, a record separator and [`Entry::canonical`], lowercase hex.
    #[must_use]
    pub fn compute_hash(&self) -> String {
        chain_hash(&self.prev_hash, &self.canonical())
    }
}

/// The link of every hash chain in the books: SHA-256 over the previous record's hash, a record
/// separator and the record's canonical text, lowercase hex.
#[must_use]
pub fn chain_hash(prev_hash: &str, canonical: &str) -> String {
    let mut data = prev_hash.as_bytes().to_vec();
    data.push(0x1e);
    data.extend_from_slice(canonical.as_bytes());
    let digest: [u8; 32] = Sha256::digest(&data).into();
    hex(&digest)
}

/// A record of a hash chain: the sales journal's entries and the books journal's records.
pub trait Chained {
    /// 1, 2, 3 ... without gaps.
    fn seq(&self) -> i64;
    fn prev_hash(&self) -> &str;
    fn hash(&self) -> &str;
    /// The hash the record's content gives now.
    fn compute_hash(&self) -> String;
}

impl Chained for Entry {
    fn seq(&self) -> i64 {
        self.seq
    }

    fn prev_hash(&self) -> &str {
        &self.prev_hash
    }

    fn hash(&self) -> &str {
        &self.hash
    }

    fn compute_hash(&self) -> String {
        Entry::compute_hash(self)
    }
}

/// `entry` as the journal's entry `seq` after the entry whose hash is `prev_hash`.
#[must_use]
pub fn seal(mut entry: Entry, seq: i64, prev_hash: &str) -> Entry {
    entry.seq = seq;
    entry.prev_hash = prev_hash.to_string();
    entry.hash = entry.compute_hash();
    entry
}

/// Lowercase hex.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 15)] as char);
    }
    s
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
    verify_chain(entries, first_seq, prev_hash)
}

/// Verifies any chain: `records` must start at `first_seq` after the record whose hash is
/// `prev_hash`, each pointing to its predecessor and matching its own content.
pub fn verify_chain<T: Chained>(
    records: &[T],
    first_seq: i64,
    prev_hash: &str,
) -> Result<usize, ChainError> {
    let mut prev = prev_hash.to_string();
    for (expected, r) in (first_seq..).zip(records) {
        if r.seq() != expected {
            return Err(ChainError::Gap {
                expected,
                found: r.seq(),
            });
        }
        if r.prev_hash() != prev {
            return Err(ChainError::BadLink { seq: r.seq() });
        }
        if r.compute_hash() != r.hash() {
            return Err(ChainError::BadHash { seq: r.seq() });
        }
        prev = r.hash().to_string();
    }
    Ok(records.len())
}

#[cfg(test)]
#[path = "tests/journal_tests.rs"]
mod tests;
