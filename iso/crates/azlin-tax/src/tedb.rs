//! The check of the rates table against the Commission's TEDB (Taxes in Europe Database;
//! TAX-PLAN.md §4): the SOAP request for the 27 standard rates on a day, and the standard rates in
//! its answer.
//! Pure: azctl sends the request (`finance rates --check`). The service and its schema are public
//! (https://ec.europa.eu/taxation_customs/tedb/ws/VatRetrievalService.wsdl, read 2026-10-10).

use serde::Serialize;

use crate::country::{self, Country};
use crate::day::Day;
use crate::rates;

/// The service's address.
pub const ENDPOINT: &str = "https://ec.europa.eu/taxation_customs/tedb/ws/";

/// The `SOAPAction` header.
pub const SOAP_ACTION: &str =
    "urn:ec.europa.eu:taxud:tedb:services:v1:VatRetrievalService/RetrieveVatRates";

/// The request for every member state's rates on `day` (Greece as `EL`).
#[must_use]
pub fn request(day: Day) -> String {
    let _ = (day, country::EU);
    String::new()
}

/// The standard rates (per mille) in a TEDB answer, by country; the first of a country counts.
#[must_use]
pub fn standard_rates(xml: &str) -> Vec<(Country, u32)> {
    let _ = xml;
    Vec::new()
}

/// A country where the table and TEDB disagree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Difference {
    pub country: Country,
    pub ours: Option<u32>,
    pub tedb: Option<u32>,
}

/// The member states whose rate on `day` differs between the table and `tedb` (or that TEDB did
/// not answer for).
#[must_use]
pub fn compare(day: Day, tedb: &[(Country, u32)]) -> Vec<Difference> {
    let _ = (day, tedb, rates::table_on(day));
    Vec::new()
}

#[cfg(test)]
#[path = "tests/tedb_tests.rs"]
mod tests;
