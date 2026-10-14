//! The filings as ELSTER takes them: the UStVA as its XML (`Anmeldungssteuern`, version 2026),
//! the ZM as ELSTER's CSV import (version 3.0), the ELSTER transfer envelope for a direct
//! submission, and the dry run's plausibility checks.
//!
//! The UStVA's XML follows the structure of ELSTER's published samples: the namespace
//! `http://finkonsens.de/elster/elsteranmeldung/ustva/v<year>`, the Kennzahlen as `Kz..`
//! elements in ascending order, the bases in whole euros and the taxes with two decimals, the
//! period as `01`..`12` or `41`..`44`, the 13-digit ELSTER tax number, the manufacturer id in
//! Kz 09. The schema itself (the XSD of the ERiC developer package, behind ELSTER's developer
//! login) was not available: ERiC's validation is the final word, and the first real filing goes
//! through ERiC's check or Mein ELSTER's upload preview first.
//!
//! The envelope (`Elster` / `TransferHeader` version 11) is what ERiC sends; Mein ELSTER's upload
//! takes the `Anmeldungssteuern` part alone. The ZM CSV is ELSTER's "Import von Meldelisten"
//! format 3.0 (UTF-8, two version lines, then the column names).

use serde::Serialize;

use crate::day::{Day, Period};
use crate::money::{self, Cents};
use crate::returns::{Ustva, ZmLine};

/// The UStVA schema of the year the books file for.
pub const USTVA_NAMESPACE: &str = "http://finkonsens.de/elster/elsteranmeldung/ustva/v2026";
pub const USTVA_VERSION: &str = "2026";
/// ELSTER's transfer envelope.
pub const ELSTER_NAMESPACE: &str = "http://www.elster.de/elsterxml/schema/v11";
/// ELSTER's mark of a test submission (accepted, never processed).
pub const TEST_MARK: &str = "700000004";
/// ELSTER's shared test manufacturer id; real filings need the company's own (ERiC refuses the
/// test id for them).
pub const TEST_MANUFACTURER_ID: &str = "74931";
/// The most lines one ZM import takes.
pub const ZM_MAX_LINES: usize = 1500;
/// A UStVA payment that grows or shrinks by more than this factor against the last period, and
/// by more than EUR 100, is worth a second look.
const JUMP_FACTOR: i64 = 3;
const JUMP_FLOOR_CENTS: Cents = 10_000;

/// The company as the filings name it (`finance.toml` `[company]`, kept on the operator's machine
/// only). Business data: the UG's name, its registered address, its tax numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Company {
    pub name: String,
    /// Street and house number.
    pub street: String,
    pub zip: String,
    pub city: String,
    /// The tax number in ELSTER's 13-digit form (the tax office's number first).
    pub tax_number: String,
    /// The VAT ID (USt-IdNr.), for the ZM and the reverse-charge invoices.
    pub vat_id: String,
    /// The business phone and email ELSTER may contact; empty leaves them out.
    pub phone: String,
    pub email: String,
}

/// What an envelope carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    Ustva,
    Bilanz,
}

/// How serious a dry run's finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Nothing may be sent.
    Error,
    /// Look before sending.
    Warn,
    /// Worth knowing.
    Info,
}

/// One finding of a dry run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub level: Level,
    pub text: String,
}

/// `s` escaped for XML text and attributes.
#[must_use]
pub fn escape(s: &str) -> String {
    todo!("RED")
}

/// The UStVA's period code: the month `01`..`12`, or `41`..`44` for a quarter.
#[must_use]
pub fn zeitraum(period: Period) -> Option<String> {
    todo!("RED")
}

/// Whether `s` is a tax number in ELSTER's 13-digit form.
#[must_use]
pub fn valid_tax_number(s: &str) -> bool {
    todo!("RED")
}

/// Whether `s` looks like an EU VAT ID: two capital letters, then 2 to 12 letters or digits.
#[must_use]
pub fn valid_vat_id(s: &str) -> bool {
    todo!("RED")
}

fn element(name: &str, value: &str) -> String {
    format!("<{name}>{}</{name}>", escape(value))
}

/// The UStVA as ELSTER's XML, created on `created`; `corrected` marks a corrected return
/// (Kz 10). `manufacturer_id` goes into Kz 09.
pub fn ustva_xml(
    u: &Ustva,
    c: &Company,
    manufacturer_id: &str,
    created: Day,
    corrected: bool,
) -> Result<String, String> {
    todo!("RED")
}

/// The ELSTER transfer envelope around `payload` (an XML document; its declaration is dropped)
/// for ERiC: addressed to the tax office the tax number names, marked as a test when `test`.
pub fn envelope(
    payload: &str,
    kind: DataKind,
    c: &Company,
    manufacturer_id: &str,
    product_version: &str,
    test: bool,
) -> Result<String, String> {
    todo!("RED")
}

/// The ZM lines as ELSTER's CSV import 3.0: the buyer's VAT ID, the sum in whole euros, `S` for
/// a service (all our EU business sales are services).
pub fn zm_csv(lines: &[ZmLine]) -> Result<String, String> {
    todo!("RED")
}

/// The dry run of a UStVA: what stops it, and what deserves a look. `previous` is the return
/// of the period before; `filed` says this period was filed already.
#[must_use]
pub fn ustva_checks(
    u: &Ustva,
    previous: Option<&Ustva>,
    filed: bool,
    today: Day,
    c: &Company,
) -> Vec<Check> {
    todo!("RED")
}

#[cfg(test)]
#[path = "tests/elster_tests.rs"]
mod tests;
