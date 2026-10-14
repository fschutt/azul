//! Plain CSV exports of the books: every booking line with its accounts' names and voucher, the
//! asset register, and the purchase invoices with their VAT month. UTF-8, `;`-separated, days as
//! `YYYY-MM-DD`, amounts with a point; a field with a `;`, a quote or a line break is quoted.
//!
//! They are what a tax auditor's data access asks for (§ 147 (6) AO: the data handed over in a
//! machine-readable form), and what any other bookkeeping program reads; DATEV's own format is
//! [`crate::datev`].

use crate::assets::Register;
use crate::ledger::{Booking, Tax};
use crate::money::{self, Cents};
use crate::purchases::{self, Invoice};
use crate::skr04;

/// `s` as a CSV field.
fn field(s: &str) -> String {
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// An amount, or nothing for 0 (the bookings' debit and credit columns).
fn amount_or_empty(c: Cents) -> String {
    if c == 0 {
        String::new()
    } else {
        money::euros(c)
    }
}

/// The word for a booking's VAT in the export.
fn tax_word(t: &Tax) -> &'static str {
    match t {
        Tax::None => "none",
        Tax::InputVat { .. } => "input_vat",
        Tax::OutputVat { .. } => "output_vat",
        Tax::Oss { .. } => "oss",
        Tax::EuBusiness { .. } => "eu_business",
        Tax::ReverseCharge { .. } => "reverse_charge",
        Tax::EuAcquisition => "eu_acquisition",
    }
}

fn csv(header: &str, rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let mut out = String::from(header);
    out.push('\n');
    for r in rows {
        let line: Vec<String> = r.iter().map(|f| field(f)).collect();
        out.push_str(&line.join(";"));
        out.push('\n');
    }
    out
}

/// Every booking spelled out into its lines, in the bookings' order.
#[must_use]
pub fn bookings_csv(bookings: &[Booking]) -> String {
    todo!("RED")
}

/// The asset register of a year, one line per asset (the expensed parts after them).
#[must_use]
pub fn register_csv(r: &Register) -> String {
    todo!("RED")
}

/// The purchase invoices with their UStVA month.
#[must_use]
pub fn invoices_csv(invoices: &[Invoice]) -> String {
    todo!("RED")
}

#[cfg(test)]
#[path = "tests/export_tests.rs"]
mod tests;
