//! Country codes (ISO 3166-1 alpha-2) and the EU VAT area (Art. 6 and 7 VAT Directive; TAX-PLAN.md
//! §4). Evidence, rates and returns all work from these two letters, never from an address (D37).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Two upper-case ASCII letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Country([u8; 2]);

impl Country {
    /// Germany, the seller's country.
    pub const DE: Country = Country(*b"DE");

    /// Two ASCII letters in any case, trimmed. `EL` (the EU's code for Greece) is `GR`, `UK` is
    /// `GB`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Country> {
        let b = s.trim().as_bytes();
        if b.len() != 2 || !b.iter().all(u8::is_ascii_alphabetic) {
            return None;
        }
        let code = [b[0].to_ascii_uppercase(), b[1].to_ascii_uppercase()];
        Some(Country(match &code {
            b"EL" => *b"GR",
            b"UK" => *b"GB",
            _ => code,
        }))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("??")
    }
}

impl fmt::Display for Country {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<Country> for String {
    fn from(c: Country) -> String {
        c.as_str().to_string()
    }
}

impl TryFrom<String> for Country {
    type Error = String;

    fn try_from(s: String) -> Result<Country, String> {
        Country::parse(&s).ok_or_else(|| format!("not a country code: {s:?}"))
    }
}

/// The 27 member states, alphabetically by code.
pub const EU: [&str; 27] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK",
];

/// Territories with a code of their own that lie outside the EU VAT area although they belong to a
/// member state (Art. 6 VAT Directive; the Commission's territorial-scope table): Åland, the French
/// overseas departments and collectivities, the Faroe Islands and Greenland. Everything else
/// outside [`EU`] is a third country anyway; Monaco is the exception the other way ([`vat_area`]).
pub const OUTSIDE_TERRITORIES: [&str; 9] = ["AX", "GP", "GF", "MQ", "RE", "YT", "MF", "FO", "GL"];

/// Where a code sits for VAT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VatArea {
    /// In the EU VAT area: the member state whose VAT applies (Monaco counts as France, Art. 7).
    Eu(Country),
    /// Outside the EU VAT area: a third country, or a territory with its own code (§4).
    Outside,
}

/// The VAT area of `c`.
#[must_use]
pub fn vat_area(c: Country) -> VatArea {
    if is_member_state(c) {
        VatArea::Eu(c)
    } else if c.as_str() == "MC" {
        VatArea::Eu(Country(*b"FR"))
    } else {
        VatArea::Outside
    }
}

/// One of the 27.
#[must_use]
pub fn is_member_state(c: Country) -> bool {
    EU.contains(&c.as_str())
}

/// The code the OSS return and the EU's VAT systems use: Greece is `EL`, everyone else their ISO
/// code.
#[must_use]
pub fn oss_code(c: Country) -> String {
    match c.as_str() {
        "GR" => "EL".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "tests/country_tests.rs"]
mod tests;
