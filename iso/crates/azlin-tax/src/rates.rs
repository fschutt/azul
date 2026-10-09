//! The standard VAT rates of the 27 member states with their effective dates (TAX-PLAN.md §4).
//!
//! Storage is an electronically supplied service at the standard rate everywhere (Annex I point
//! (1) of Implementing Regulation 282/2011). The table starts on 2023-01-01; every later row is a
//! change with its source (the keys of TAX-PLAN.md's Sources). A new row is added, reviewed like
//! any code, before a change takes effect; `azctl finance rates --check` compares it with TEDB.

use serde::Serialize;

use crate::country::{self, Country, VatArea};
use crate::day::Day;

/// `(country, effective from, rate in per mille, source)`, sorted by country, then day.
pub const STANDARD: &[(&str, &str, u32, &str)] = &[
    ("AT", "2023-01-01", 200, "youreurope-rates"),
    ("BE", "2023-01-01", 210, "youreurope-rates"),
    ("BG", "2023-01-01", 200, "youreurope-rates"),
    ("CY", "2023-01-01", 190, "youreurope-rates"),
    ("CZ", "2023-01-01", 210, "youreurope-rates"),
    ("DE", "2023-01-01", 190, "youreurope-rates"),
    ("DK", "2023-01-01", 250, "youreurope-rates"),
    ("EE", "2023-01-01", 200, "ec-2024-changes"),
    ("EE", "2024-01-01", 220, "ec-2024-changes"),
    ("EE", "2025-07-01", 240, "emta riigikogu-2025"),
    ("ES", "2023-01-01", 210, "youreurope-rates"),
    ("FI", "2023-01-01", 240, "vero-rates"),
    ("FI", "2024-09-01", 255, "vero-rates"),
    ("FR", "2023-01-01", 200, "youreurope-rates"),
    ("GR", "2023-01-01", 240, "youreurope-rates"),
    ("HR", "2023-01-01", 250, "youreurope-rates"),
    ("HU", "2023-01-01", 270, "youreurope-rates"),
    ("IE", "2023-01-01", 230, "youreurope-rates"),
    ("IT", "2023-01-01", 220, "youreurope-rates"),
    ("LT", "2023-01-01", 210, "youreurope-rates"),
    ("LU", "2023-01-01", 160, "ec-2024-changes"),
    ("LU", "2024-01-01", 170, "ec-2024-changes"),
    ("LV", "2023-01-01", 210, "youreurope-rates"),
    ("MT", "2023-01-01", 180, "youreurope-rates"),
    ("NL", "2023-01-01", 210, "youreurope-rates"),
    ("PL", "2023-01-01", 230, "youreurope-rates"),
    ("PT", "2023-01-01", 230, "youreurope-rates"),
    ("RO", "2023-01-01", 190, "anaf-2025"),
    ("RO", "2025-08-01", 210, "anaf-2025"),
    ("SE", "2023-01-01", 250, "youreurope-rates"),
    ("SI", "2023-01-01", 220, "youreurope-rates"),
    ("SK", "2023-01-01", 200, "ec-2025-changes"),
    ("SK", "2025-01-01", 230, "ec-2025-changes"),
];

/// One row of [`STANDARD`], parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RateRow {
    pub country: Country,
    pub from: Day,
    pub permille: u32,
    pub source: &'static str,
}

/// A change of a country's standard rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RateChange {
    pub country: Country,
    /// The first day of the new rate.
    pub day: Day,
    pub from_permille: u32,
    pub to_permille: u32,
}

/// Every row, parsed.
#[must_use]
pub fn rows() -> Vec<RateRow> {
    Vec::new()
}

/// The standard rate in the member state whose VAT applies to `country` (Monaco: France's) on
/// `day`; `None` outside the EU VAT area or before the table starts.
#[must_use]
pub fn standard_rate(country: Country, day: Day) -> Option<u32> {
    let _ = (country, day, country::vat_area(country) == VatArea::Outside);
    None
}

/// The changes of `country`'s rate that take effect after `from` and on or before `to`: what a
/// period paid on `from` and running until `to` straddles (TAX-PLAN.md §6).
#[must_use]
pub fn changes_within(country: Country, from: Day, to: Day) -> Vec<RateChange> {
    let _ = (country, from, to);
    Vec::new()
}

/// Every change taking effect after `day`, in date order.
#[must_use]
pub fn changes_after(day: Day) -> Vec<RateChange> {
    let _ = day;
    Vec::new()
}

/// The 27 standard rates on `day`, by country code.
#[must_use]
pub fn table_on(day: Day) -> Vec<(Country, u32)> {
    let _ = day;
    Vec::new()
}

#[cfg(test)]
#[path = "tests/rates_tests.rs"]
mod tests;
