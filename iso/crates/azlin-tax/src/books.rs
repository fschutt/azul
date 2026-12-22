//! The books journal (`books_journal`): every record of the books that does not come from a
//! sale - purchase invoices, their cancellations and payments, manual bookings (the capital paid
//! in, a payout reaching the bank), and the frozen figures of a closed year.
//!
//! Like the sales journal it is append-only and hash-chained (§ 146 (4) AO): azctl never changes a
//! record, a mistake is undone by a new record (a storno cancels an invoice, a manual booking
//! reverses another). The chain covers the record's body exactly as stored (the JSON text azctl
//! wrote), so verifying needs no parsing, and a field changed in place shows unless the hashes
//! from that record on were recomputed. It shares the sales journal's limit: a cut tail is not
//! found either, nothing outside the database holds the head (see [`journal`], T2-15).

use serde::{Deserialize, Serialize};

use crate::day::Day;
use crate::journal::{self, ChainError, Chained, GENESIS};
use crate::money::Cents;
use crate::purchases::Invoice;

/// What a record holds (its `kind` column).
pub mod kind {
    /// A purchase invoice ([`crate::purchases::Invoice`]).
    pub const INVOICE: &str = "invoice";
    /// The cancellation of an invoice record ([`super::Storno`]).
    pub const STORNO: &str = "storno";
    /// An invoice paid after it was recorded ([`super::Payment`]).
    pub const PAYMENT: &str = "payment";
    /// A booking typed in by the operator ([`crate::ledger::Booking`]).
    pub const MANUAL: &str = "manual";
    /// A closed year's figures, frozen ([`super::Closing`]).
    pub const CLOSING: &str = "closing";
    pub const ALL: [&str; 5] = [INVOICE, STORNO, PAYMENT, MANUAL, CLOSING];
}

/// One record of the books journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// 1, 2, 3 ... without gaps, in the order recorded.
    pub seq: i64,
    /// The voucher's day (the invoice's date, the booking's day).
    pub day: Day,
    /// One of [`kind::ALL`].
    pub kind: String,
    /// The payload as stored: JSON text, hashed byte for byte.
    pub body: String,
    pub prev_hash: String,
    pub hash: String,
}

impl Record {
    /// The text the hash covers: a version tag and the record's fields.
    #[must_use]
    pub fn canonical(&self) -> String {
        [
            "azlin-books-v1",
            &self.seq.to_string(),
            &self.day.to_string(),
            &self.kind,
            &self.body,
        ]
        .join("\u{1f}")
    }
}

impl Chained for Record {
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
        journal::chain_hash(&self.prev_hash, &self.canonical())
    }
}

/// `record` as number `seq` after the record whose hash is `prev_hash`.
#[must_use]
pub fn seal(mut record: Record, seq: i64, prev_hash: &str) -> Record {
    record.seq = seq;
    record.prev_hash = prev_hash.to_string();
    record.hash = record.compute_hash();
    record
}

/// Verifies the whole books journal from record 1; the number of records checked.
pub fn verify(records: &[Record]) -> Result<usize, ChainError> {
    journal::verify_chain(records, 1, GENESIS)
}

/// The cancellation of an invoice record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storno {
    /// The invoice record's `seq`.
    pub cancels: i64,
    /// Why ("typed the wrong amount"), for the books.
    pub reason: String,
}

/// An invoice paid after it was recorded open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payment {
    /// The invoice record's `seq`.
    pub invoice: i64,
    /// The day the money left the bank.
    pub day: Day,
}

/// A closed year: the figures as they stood when it was closed, so a later change of an asset
/// record shows up as a difference instead of rewriting the past.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closing {
    pub year: i64,
    /// The year-end document as JSON (the balance sheet, the income statement, the register).
    pub figures: String,
    /// The SHA-256 of `figures`, to compare with a recomputation.
    pub digest: String,
    /// The year's result after taxes.
    pub net_income_cents: Cents,
}

/// The invoices in effect: each recorded invoice (by its record's `seq`), paid on the day of its
/// payment record if there is one, and for each storno a mirror of the cancelled invoice on the
/// storno's day - so the original stays in its period and the cancellation lands in its own.
/// An invoice is mirrored once: a second storno of it (two writers at once, the books journal's
/// head moved between one's check and its append) cancels nothing more, it would have taken the
/// expense and the input VAT out twice (REVIEW28 C6-19).
#[must_use]
pub fn invoices(
    recorded: &[(i64, Invoice)],
    stornos: &[(Day, Storno)],
    payments: &[Payment],
) -> Vec<Invoice> {
    let mut out: Vec<Invoice> = recorded
        .iter()
        .map(|(seq, inv)| {
            let mut inv = inv.clone();
            if let Some(p) = payments.iter().find(|p| p.invoice == *seq) {
                inv.paid = Some(p.day);
            }
            inv
        })
        .collect();
    let mut cancelled = std::collections::BTreeSet::new();
    for (day, s) in stornos {
        if !cancelled.insert(s.cancels) {
            continue;
        }
        let Some(original) = out
            .iter()
            .zip(recorded)
            .find(|(_, (seq, _))| *seq == s.cancels)
            .map(|(inv, _)| inv.clone())
        else {
            continue;
        };
        let mut mirror = original;
        mirror.id = format!("storno-{}", s.cancels);
        mirror.number = format!("STORNO {}", mirror.number);
        mirror.day = *day;
        mirror.service_from = None;
        mirror.service_to = None;
        mirror.net = -mirror.net;
        mirror.vat = -mirror.vat;
        mirror.paid = mirror.paid.map(|_| *day);
        mirror.note = s.reason.clone();
        out.push(mirror);
    }
    out
}

#[cfg(test)]
#[path = "tests/books_tests.rs"]
mod tests;
