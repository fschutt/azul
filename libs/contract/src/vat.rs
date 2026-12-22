//! The VAT number of a business: what the order of a drive or of credit names as
//! [`BUSINESS_VAT_ID_FIELD`]. This checks its form. Whether the number exists is for the tax offices to say.

use core::fmt;

/// The field of an order that names it.
pub const BUSINESS_VAT_ID_FIELD: &str = "business_vat_id";

/// The longest text that is read as a VAT number, spaces and dots included.
const TEXT_MAX: usize = 64;

/// The forms of the numbers behind their two letters, by member state (and Northern Ireland, `XI`), as the
/// European Commission lists them: `9` is a digit, `A` a letter, `X` one of the two, anything else itself.
static FORMS: [(&str, &[&str]); 28] = [
    ("AT", &["U99999999"]),
    ("BE", &["0999999999", "1999999999"]),
    ("BG", &["999999999", "9999999999"]),
    ("CY", &["99999999A"]),
    ("CZ", &["99999999", "999999999", "9999999999"]),
    ("DE", &["999999999"]),
    ("DK", &["99999999"]),
    ("EE", &["999999999"]),
    ("EL", &["999999999"]),
    ("ES", &["X9999999X"]),
    ("FI", &["99999999"]),
    ("FR", &["XX999999999"]),
    ("HR", &["99999999999"]),
    ("HU", &["99999999"]),
    ("IE", &["9999999A", "9999999AA", "9X99999A"]),
    ("IT", &["99999999999"]),
    ("LT", &["999999999", "999999999999"]),
    ("LU", &["99999999"]),
    ("LV", &["99999999999"]),
    ("MT", &["99999999"]),
    ("NL", &["999999999B99"]),
    ("PL", &["9999999999"]),
    ("PT", &["999999999"]),
    (
        "RO",
        &[
            "99", "999", "9999", "99999", "999999", "9999999", "99999999", "999999999", "9999999999",
        ],
    ),
    ("SE", &["999999999999"]),
    ("SI", &["99999999"]),
    ("SK", &["9999999999"]),
    ("XI", &["999999999", "999999999999"]),
];

/// A VAT number of the European Union in the one way it is kept: upper case, without spaces, dots and
/// hyphens, `DE123456789`. It may be the number of a person, so `Debug` shows its country only.
#[derive(Clone, PartialEq, Eq)]
pub struct VatId(String);

/// The text is no VAT number of the European Union.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAVatId;

impl fmt::Display for NotAVatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a VAT number of the EU is two letters for the country and its number, for example DE123456789")
    }
}

impl std::error::Error for NotAVatId {}

fn fits(form: &str, number: &str) -> bool {
    form.len() == number.len()
        && form.bytes().zip(number.bytes()).all(|(want, is)| match want {
            b'9' => is.is_ascii_digit(),
            b'A' => is.is_ascii_uppercase(),
            b'X' => is.is_ascii_digit() || is.is_ascii_uppercase(),
            other => is == other,
        })
}

impl VatId {
    /// The number a person typed. Greece may be written `GR`, its number starts with `EL`.
    ///
    /// # Errors
    ///
    /// [`NotAVatId`] for a country outside the EU, and for a number that has not the form of its country.
    pub fn parse(text: &str) -> Result<VatId, NotAVatId> {
        if text.len() > TEXT_MAX {
            return Err(NotAVatId);
        }
        let mut id: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '.' | '-'))
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if id.starts_with("GR") {
            id.replace_range(..2, "EL");
        }
        let (country, number) = id.split_at_checked(2).ok_or(NotAVatId)?;
        let known = FORMS.iter().find(|(code, _)| *code == country);
        let (_, forms) = known.ok_or(NotAVatId)?;
        if forms.iter().any(|form| fits(form, number)) {
            Ok(VatId(id))
        } else {
            Err(NotAVatId)
        }
    }

    /// The number, as an order names it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The country of the number, as ISO 3166 has it (`GR` for `EL`, `GB` for Northern Ireland's `XI`).
    #[must_use]
    pub fn country(&self) -> &str {
        match self.0.get(..2) {
            Some("EL") => "GR",
            Some("XI") => "GB",
            Some(code) => code,
            None => "",
        }
    }

    /// Whether a business in `country` (ISO 3166) can have such a number: whether an order asks for one.
    #[must_use]
    pub fn exists_in(country: &str) -> bool {
        let code = match country {
            "GR" => "EL",
            "GB" => "XI",
            other => other,
        };
        FORMS.iter().any(|(known, _)| *known == code)
    }
}

impl fmt::Debug for VatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VatId({}..)", self.country())
    }
}

#[cfg(test)]
#[path = "vat_test.rs"]
mod vat_test;
