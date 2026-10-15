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
        Tax::Foreign { .. } => "foreign_vat",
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
    let rows = bookings.iter().flat_map(|b| {
        b.lines().into_iter().map(move |l| {
            vec![
                b.day.to_string(),
                b.doc.clone(),
                b.text.clone(),
                l.account.clone(),
                skr04::name(&l.account),
                amount_or_empty(l.debit),
                amount_or_empty(l.credit),
                tax_word(&b.tax).to_string(),
                b.source.clone(),
            ]
        })
    });
    csv(
        "day;voucher;text;account;account_name;debit;credit;vat;source",
        rows,
    )
}

/// The asset register of a year, one line per asset (the expensed parts after them).
#[must_use]
pub fn register_csv(r: &Register) -> String {
    let rows = r.lines.iter().chain(&r.expensed).map(|l| {
        vec![
            l.id.clone(),
            l.kind.clone(),
            l.label.clone(),
            l.supplier.clone(),
            l.invoice_ref.clone(),
            l.acquired.to_string(),
            l.method.as_str().to_string(),
            l.life_months.to_string(),
            money::euros(l.cost),
            money::euros(l.opening),
            money::euros(l.addition),
            money::euros(l.depreciation),
            money::euros(l.disposal),
            money::euros(l.proceeds),
            money::euros(l.closing),
            l.disposed.map(|d| d.to_string()).unwrap_or_default(),
            l.asset_account.to_string(),
            l.depreciation_account.to_string(),
        ]
    });
    csv(
        "id;kind;label;supplier;invoice;acquired;method;life_months;cost;opening;addition;\
         depreciation;disposal;proceeds;closing;disposed;asset_account;depreciation_account",
        rows,
    )
}

/// The purchase invoices with their UStVA month.
#[must_use]
pub fn invoices_csv(invoices: &[Invoice]) -> String {
    let day = |d: Option<crate::day::Day>| d.map(|d| d.to_string()).unwrap_or_default();
    let rows = invoices.iter().map(|i| {
        vec![
            i.id.clone(),
            i.supplier.clone(),
            i.number.clone(),
            i.day.to_string(),
            day(i.service_from),
            day(i.service_to),
            money::euros(i.net),
            money::euros(i.vat),
            i.treatment.as_str().to_string(),
            i.category.as_str().to_string(),
            purchases::tax_month(i).to_string(),
            day(i.paid),
            i.asset_id.clone().unwrap_or_default(),
            i.note.clone(),
        ]
    });
    csv(
        "id;supplier;invoice;day;service_from;service_to;net;vat;treatment;category;vat_month;\
         paid;asset;note",
        rows,
    )
}

#[cfg(test)]
#[path = "tests/export_tests.rs"]
mod tests;
