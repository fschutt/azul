//! Azlin's own VAT (iso/docs/TAX-PLAN.md): the country evidence and its resolution, the dated rates
//! table, the VAT split, the thresholds, the append-only journal, the German and OSS returns, the
//! DATEV export, the filing calendar, provider fees and the revenue-vs-cost projection.
//!
//! Pure: no I/O, no clock, no network. Callers pass the day in ([`day::Day`], UTC), and the token
//! server and azctl do the reading and writing. It works from country codes, amounts, rates, days
//! and provider references only - never a name, an email, an address, an IP or a drive (D37).
//!
//! Not legal or tax advice: TAX-PLAN.md §16 lists what the tax advisor must confirm.

#![forbid(unsafe_code)]

pub mod annual;
pub mod assets;
pub mod booking;
pub mod books;
pub mod costmodel;
pub mod country;
pub mod datev;
pub mod day;
pub mod deadlines;
pub mod ebilanz;
pub mod elster;
pub mod evidence;
pub mod export;
pub mod fees;
pub mod foreign;
pub mod fx;
pub mod journal;
pub mod jurisdictions;
pub mod ledger;
pub mod money;
pub mod project;
pub mod purchases;
pub mod rates;
pub mod returns;
pub mod skr04;
pub mod tedb;
pub mod threshold;
pub mod yearend;

#[cfg(test)]
#[path = "tests/fx_tests.rs"]
mod fx_tests;

pub use country::Country;
pub use day::{Day, Month, Period, Quarter};
pub use money::Cents;
