//! The year's other filings: the annual VAT return, the corporate and trade tax returns (their
//! figures, line by line, as the forms ask), the deposit of the balance sheet with the
//! Unternehmensregister, and the checklist of the one-time Transparenzregister entry.
//!
//! The figures come from the year-end ([`crate::yearend`]); what the operator still does by hand
//! is said with each: the forms' ERiC XML (Feldkennungen of KSt 1, GewSt 1 A, USt 2 A) is part of
//! ELSTER's developer package and not built here, so these returns are typed into Mein ELSTER
//! from the lines below until the ERiC path exists.

use serde::Serialize;

use crate::day::{Day, Period};
use crate::elster::{escape, Company};
use crate::journal::Entry;
use crate::money::{self, Cents};
use crate::purchases::{self, Invoice};
use crate::returns::{self, Ustva};
use crate::yearend::{self, YearEnd};

/// One line of a return as the operator types it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// Where it goes on the form.
    pub label: String,
    /// The amount, as the form wants it (euros with cents, or whole euros).
    pub value: String,
}

fn line(label: &str, value: String) -> Line {
    Line {
        label: label.to_string(),
        value,
    }
}

/// The annual VAT return.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VatAnnual {
    pub year: i64,
    /// The year's figures, Kennzahl by Kennzahl (the annual form uses the UStVA's numbers).
    pub ustva: Ustva,
    /// What the year's UStVAs paid (their Kz 83 as filed).
    pub prepaid_cents: Cents,
    /// What is still owed (negative: refunded).
    pub remaining_cents: Cents,
}

/// The annual VAT return of `year`: the sales of `entries`, the purchases of `invoices`, against
/// `prepaid` (the year's UStVAs as filed).
#[must_use]
pub fn vat_annual(entries: &[Entry], invoices: &[Invoice], year: i64, prepaid: Cents) -> VatAnnual {
    todo!("RED")
}

/// The corporate tax return's figures (KSt 1, with the loss statement).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CorporateTaxReturn {
    pub year: i64,
    /// The surplus of the statements.
    pub net_income_cents: Cents,
    /// Corporate tax, surcharge and trade tax booked in the year: not deductible (§ 10 Nr. 2
    /// KStG, § 4 (5b) EStG), so added back.
    pub non_deductible_taxes_cents: Cents,
    /// The income before the loss deduction.
    pub income_cents: Cents,
    pub loss_used_cents: Cents,
    pub taxable_income_euros: i64,
    pub corporate_tax_cents: Cents,
    pub solidarity_cents: Cents,
    pub prepaid_cents: Cents,
    /// What the assessment will ask for (negative: refunded).
    pub remaining_cents: Cents,
    /// The loss carried into the next year (the statement of § 10d (4) EStG).
    pub loss_carried_cents: Cents,
    pub lines: Vec<Line>,
}

/// The corporate tax return of the closed year `ye`.
#[must_use]
pub fn corporate_tax_return(ye: &YearEnd) -> CorporateTaxReturn {
    todo!("RED")
}

/// The trade tax return's figures (GewSt 1 A, with the trade loss statement).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TradeTaxReturn {
    pub year: i64,
    /// The profit as the corporate tax computes it, before the loss deduction.
    pub profit_cents: Cents,
    pub add_backs_cents: Cents,
    /// The trade income, rounded down to whole EUR 100.
    pub trade_income_euros: i64,
    /// The Steuermessbetrag (3.5 %): the tax office sets it, the municipality applies its rate.
    pub base_cents: Cents,
    pub hebesatz_percent: u32,
    pub trade_tax_cents: Cents,
    pub prepaid_cents: Cents,
    pub remaining_cents: Cents,
    pub loss_carried_cents: Cents,
    pub lines: Vec<Line>,
}

/// The trade tax return of the closed year `ye` at the municipality's `hebesatz_percent`.
#[must_use]
pub fn trade_tax_return(ye: &YearEnd, hebesatz_percent: u32) -> TradeTaxReturn {
    todo!("RED")
}

/// The deposit of a micro company's balance sheet (Hinterlegung, § 326 (2) HGB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deposit {
    pub year: i64,
    /// § 325 (1a) HGB: twelve months after the closing day.
    pub due: Day,
    /// `(key, label, cents)` of the shortened balance sheet, assets then equity and liabilities.
    pub lines: Vec<(String, String, Cents)>,
    /// The statements below the balance sheet that replace the notes.
    pub statements: Vec<String>,
    /// The document to upload or type into the Unternehmensregister's deposit form.
    pub html: String,
}

fn german_date(d: Day) -> String {
    let (y, m, dd) = d.ymd();
    format!("{dd:02}.{m:02}.{y:04}")
}

fn german_euros(c: Cents) -> String {
    let s = money::euros(c);
    let (int, frac) = s.split_once('.').unwrap_or((s.as_str(), "00"));
    let (sign, digits) = match int.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", int),
    };
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    format!("{sign}{grouped},{frac} EUR")
}

/// The deposit of the closed year `ye`: the balance sheet with the lettered items a micro company
/// may stop at (§ 266 (1) Satz 4 HGB), the equity spelled out (§ 42 (1) GmbHG), and below it
/// what replaces the notes (§ 264 (1) Satz 5 HGB) and the company's register data (§ 264 (1a)
/// HGB). No income statement: a micro company deposits the balance sheet only.
#[must_use]
pub fn deposit(ye: &YearEnd, c: &Company) -> Deposit {
    todo!("RED")
}

/// The one-time Transparenzregister entry: what to enter and where. Nothing of it is stored by
/// the books: the operator types it into the register's own form.
#[must_use]
pub fn transparency_checklist(c: &Company) -> Vec<String> {
    todo!("RED")
}

#[cfg(test)]
#[path = "tests/annual_tests.rs"]
mod tests;
