//! The double-entry books in SKR 04: every business event as a booking (debit account, credit
//! account, amount, VAT), and the balances and the trial balance they add up to.
//!
//! The bookings are derived, never typed twice: the sales from the sales journal, the purchases
//! from the purchase invoices of the books journal, the write-offs and disposals from the asset
//! register, the tax payments from the recorded filings; only what has no other source (the
//! capital paid in, a payout reaching the bank, a tax prepayment) is a manual booking. Because
//! every source is append-only and hash-chained, the books are too (GoBD).
//!
//! A booking is in DATEV's shape: one amount between two accounts, with the VAT said by its tax
//! (or by an automatic account). [`Booking::lines`] spells it out into the debit and credit lines
//! the balances need. A negative amount books the mirror (a reversal swaps the sides).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::assets::{self, Asset, Method, Register};
use crate::country::Country;
use crate::datev::{self, DatevSettings};
use crate::day::Day;
use crate::journal::{Entry, Scheme};
use crate::money::{self, Cents};
use crate::purchases::{self, Category, Invoice, Treatment};
use crate::skr04;

/// The rate of the reverse charge and the intra-EU acquisitions the books handle (§ 12 (1) UStG).
const RATE_19: u32 = 190;

/// The VAT of a booking.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tax {
    /// None, or what an automatic account says by itself is spelled out by another variant.
    #[default]
    None,
    /// A German purchase: the amount is gross, `vat` of it is input VAT.
    InputVat { rate_permille: u32, vat: Cents },
    /// A German sale: the amount is gross, `vat` of it is owed.
    OutputVat { rate_permille: u32, vat: Cents },
    /// A sale taxed in another member state through the OSS: gross, `vat` owed to the BZSt.
    Oss {
        country: Country,
        rate_permille: u32,
        vat: Cents,
    },
    /// A sale to a business in another member state: no German VAT, the buyer's VAT ID for the
    /// export and the ZM.
    EuBusiness { vat_id: String },
    /// A § 13b purchase: the amount is net; 19 % of it is owed and deducted. `foreign`: § 13b (2)
    /// (a business outside the EU), else § 13b (1).
    ReverseCharge { foreign: bool },
    /// Goods from a business in another member state: net; 19 % owed and deducted (§ 1a UStG).
    EuAcquisition,
}

/// One booking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Booking {
    /// The voucher's day (Belegdatum): it decides the period.
    pub day: Day,
    /// The voucher (Belegfeld 1): the invoice number, the checkout, `AfA-2026-s1`.
    pub doc: String,
    /// The booking text.
    pub text: String,
    /// The account debited (Konto).
    pub debit: String,
    /// The account credited (Gegenkonto).
    pub credit: String,
    /// Gross for a German VAT or the OSS, net for the reverse charge; negative books the mirror.
    pub amount: Cents,
    #[serde(default)]
    pub tax: Tax,
    /// Where it comes from (`sale:12`, `invoice:5`, `afa:2026:s1`, `manual:3`): the export's
    /// traceability back to the journals.
    #[serde(default)]
    pub source: String,
}

/// One side of a booking on one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub account: String,
    pub debit: Cents,
    pub credit: Cents,
}

fn dr(account: &str, amount: Cents) -> Line {
    Line {
        account: account.to_string(),
        debit: amount,
        credit: 0,
    }
}

fn cr(account: &str, amount: Cents) -> Line {
    Line {
        account: account.to_string(),
        debit: 0,
        credit: amount,
    }
}

/// 19 % of a net amount, rounded to the cent.
fn tax_19(net: Cents) -> Cents {
    money::div_round(i128::from(net) * i128::from(RATE_19), 1000) as Cents
}

fn input_vat_account(rate_permille: u32) -> &'static str {
    if rate_permille == 70 {
        skr04::INPUT_VAT_7
    } else {
        skr04::INPUT_VAT_19
    }
}

fn output_vat_account(rate_permille: u32) -> &'static str {
    if rate_permille == 70 {
        skr04::OUTPUT_VAT_7
    } else {
        skr04::OUTPUT_VAT_19
    }
}

impl Booking {
    /// The booking's debit and credit lines; they always balance.
    #[must_use]
    pub fn lines(&self) -> Vec<Line> {
        todo!("RED")
    }
}

// ---- where the bookings come from ----

/// The sales journal's entries as bookings: the gross on the provider's clearing account
/// against the revenue account of the entry's scheme (the accounts of `s`, SKR 04 by default).
#[must_use]
pub fn sales(entries: &[Entry], s: &DatevSettings) -> Vec<Booking> {
    todo!("RED")
}

/// One sale (or reversal) as a booking.
#[must_use]
pub fn sale(e: &Entry, s: &DatevSettings) -> Booking {
    todo!("RED")
}

/// The account an invoice's cost goes on: its asset's for a purchase of the register, else its
/// category's.
fn debit_account(inv: &Invoice, all: &[Asset]) -> &'static str {
    if inv.category != Category::Asset {
        return purchases::expense_account(inv.category, inv.treatment);
    }
    let asset = inv
        .asset_id
        .as_deref()
        .and_then(|id| all.iter().find(|a| a.id == id));
    let Some(a) = asset else {
        return skr04::EQUIPMENT;
    };
    match assets::plan(a, all).method {
        Method::Immediate => skr04::GWG,
        Method::Pool => skr04::POOL,
        Method::Expense => skr04::REPAIRS,
        Method::Rented => purchases::expense_account(Category::Hosting, inv.treatment),
        Method::OneYear | Method::StraightLine => skr04::EQUIPMENT,
    }
}

/// What an invoice takes from the bank in the end: its net and whatever VAT the supplier
/// charged (none under the reverse charge).
fn payable(inv: &Invoice) -> Cents {
    if inv.treatment.reverse_charged() {
        inv.net
    } else {
        inv.net + inv.vat
    }
}

/// The purchase invoices as bookings. An invoice paid on its day (or before) books against the
/// bank; otherwise against the payables, and its payment later moves them to the bank. Foreign
/// VAT charged by mistake is a cost of its own (nicht abziehbare Vorsteuer).
#[must_use]
pub fn purchases(invoices: &[Invoice], all: &[Asset]) -> Vec<Booking> {
    todo!("RED")
}

/// The year's write-offs and disposals from the register: each write-off on the year's last day
/// (or the day the asset left), the book value that left against the disposal accounts, and the
/// proceeds with 19 % VAT (the sale of a used server is a taxable supply) to the bank.
#[must_use]
pub fn depreciation(r: &Register) -> Vec<Booking> {
    todo!("RED")
}

/// A tax paid to (or refunded by) the tax office or the BZSt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxPayment {
    pub day: Day,
    pub what: TaxPaid,
    /// What left the bank; negative for a refund.
    pub amount: Cents,
    /// The return it settles (`ustva 2026-10`, `oss 2026-Q4`).
    pub reference: String,
}

/// Which tax a payment settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxPaid {
    /// A UStVA: against the prepayments account.
    Ustva,
    /// An OSS return: against the OSS VAT owed.
    Oss,
    /// The corporate tax (with the solidarity surcharge) of a closed year: its provision.
    CorporateTax,
    /// The trade tax of a closed year: its provision.
    TradeTax,
}

/// The tax payments as bookings against the bank.
#[must_use]
pub fn tax_payments(payments: &[TaxPayment]) -> Vec<Booking> {
    todo!("RED")
}

// ---- what the bookings add up to ----

/// Each account's balance (debits minus credits) over the bookings dated `from` to `to`.
#[must_use]
pub fn balances(bookings: &[Booking], from: Day, to: Day) -> BTreeMap<String, Cents> {
    todo!("RED")
}

/// One account of the trial balance (Summen- und Saldenliste).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrialLine {
    pub account: String,
    pub name: String,
    pub debit: Cents,
    pub credit: Cents,
    /// Debit minus credit.
    pub balance: Cents,
}

/// The trial balance of the bookings dated `from` to `to`, by account number.
#[must_use]
pub fn trial_balance(bookings: &[Booking], from: Day, to: Day) -> Vec<TrialLine> {
    todo!("RED")
}

/// What is wrong with bookings, in words: an account outside SKR 04's ranges, a booking of
/// nothing or without its voucher, VAT larger than the amount it is in.
#[must_use]
pub fn check(bookings: &[Booking]) -> Vec<String> {
    todo!("RED")
}

#[cfg(test)]
#[path = "tests/ledger_tests.rs"]
mod tests;
