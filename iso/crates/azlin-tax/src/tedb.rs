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
    let codes: String = country::EU
        .iter()
        .filter_map(|code| Country::parse(code))
        .map(|c| country::oss_code(c))
        .map(|code| format!("<urn1:isoCode>{code}</urn1:isoCode>"))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <soapenv:Envelope xmlns:soapenv=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         xmlns:urn=\"urn:ec.europa.eu:taxud:tedb:services:v1:IVatRetrievalService\" \
         xmlns:urn1=\"urn:ec.europa.eu:taxud:tedb:services:v1:IVatRetrievalService:types\">\
         <soapenv:Header/><soapenv:Body><urn:retrieveVatRatesReqMsg>\
         <urn1:memberStates>{codes}</urn1:memberStates>\
         <urn1:situationOn>{day}</urn1:situationOn>\
         </urn:retrieveVatRatesReqMsg></soapenv:Body></soapenv:Envelope>"
    )
}

/// The standard rates (per mille) in a TEDB answer, by country; the first of a country counts.
#[must_use]
pub fn standard_rates(xml: &str) -> Vec<(Country, u32)> {
    let mut out: Vec<(Country, u32)> = Vec::new();
    for result in xml.split("<vatRateResults>").skip(1) {
        let result = result.split("</vatRateResults>").next().unwrap_or_default();
        // the result's own type comes first, the rate's inside <rate>
        let Some(rate) = result.split("<rate>").nth(1) else {
            continue;
        };
        if tag(result, "type") != Some("STANDARD") || tag(rate, "type") != Some("DEFAULT") {
            continue;
        }
        let code = tag(result, "memberState").and_then(Country::parse);
        let value = tag(rate, "value").and_then(|v| v.parse::<f64>().ok());
        let (Some(c), Some(value)) = (code, value) else {
            continue;
        };
        if !out.iter().any(|(known, _)| *known == c) {
            out.push((c, (value * 10.0).round() as u32));
        }
    }
    out
}

/// The text of the first `<name>...</name>` in `s`.
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = s.find(&open)? + open.len();
    let end = start + s[start..].find(&format!("</{name}>"))?;
    Some(s[start..end].trim())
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
    rates::table_on(day)
        .into_iter()
        .filter_map(|(country, ours)| {
            let theirs = tedb.iter().find(|(c, _)| *c == country).map(|(_, r)| *r);
            let differs = theirs != Some(ours);
            differs.then_some(Difference {
                country,
                ours: Some(ours),
                tedb: theirs,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/tedb_tests.rs"]
mod tests;
