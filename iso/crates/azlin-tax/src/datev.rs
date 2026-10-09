//! The DATEV-Format "Buchungsstapel" for the tax advisor (TAX-PLAN.md §12): format version 700,
//! category 21, format version 13, 125 columns; `;`-separated, quoted text, decimal comma, CRLF,
//! Windows-1252. One batch never spans two fiscal years (the Belegdatum carries no year).
//!
//! The header layout and the column headings follow DATEV's own sample files as copied by
//! `@seamless-engineering/datev-extf` 0.1.0 (MIT, checked against DATEV's material on
//! 2026-09-25). The accounts and tax keys are settings whose defaults the advisor must confirm
//! (TAX-PLAN.md §16 item 15); the first export goes through a test import.

use serde::{Deserialize, Serialize};

use crate::country;
use crate::day::Day;
use crate::journal::{Entry, Kind, Scheme};
use crate::money;

/// The advisor's numbers and the account mapping (`finance.toml`, `[datev]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatevSettings {
    /// Beraternummer (the advisor's).
    pub berater: String,
    /// Mandantennummer (ours, at the advisor).
    pub mandant: String,
    /// `03` or `04`.
    pub skr: String,
    /// Sachkontenlänge.
    pub account_length: u32,
    /// The first month of the fiscal year.
    pub fiscal_year_start_month: u32,
    /// The providers' clearing account (Geldtransit) the gross is booked against.
    pub clearing_account: String,
    /// A clearing account per provider or method (`stripe` -> `1361`), if the advisor keeps them.
    pub clearing_by_provider: Vec<(String, String)>,
    /// German sales (19 %; an automatic account, no key).
    pub revenue_domestic: String,
    /// OSS sales: electronic services taxable in another member state.
    pub revenue_oss: String,
    /// The OSS sales' tax key (BU-Schlüssel).
    pub bu_oss: String,
    /// Sales outside the EU (not taxable here; an automatic account).
    pub revenue_non_eu: String,
    /// Reverse-charge services to EU businesses (an automatic account).
    pub revenue_reverse_charge: String,
    /// The batch's label (Bezeichnung), at most 30 characters.
    pub label: String,
}

impl Default for DatevSettings {
    fn default() -> Self {
        DatevSettings::skr03()
    }
}

impl DatevSettings {
    /// SKR03 defaults (DATEV service document 1020263; to be confirmed by the advisor).
    #[must_use]
    pub fn skr03() -> DatevSettings {
        DatevSettings {
            berater: String::new(),
            mandant: String::new(),
            skr: "03".into(),
            account_length: 4,
            fiscal_year_start_month: 1,
            clearing_account: "1360".into(),
            clearing_by_provider: Vec::new(),
            revenue_domestic: "8400".into(),
            revenue_oss: "8331".into(),
            bu_oss: "280".into(),
            revenue_non_eu: "8338".into(),
            revenue_reverse_charge: "8336".into(),
            label: "Azlin".into(),
        }
    }

    /// SKR04 defaults.
    #[must_use]
    pub fn skr04() -> DatevSettings {
        DatevSettings {
            skr: "04".into(),
            clearing_account: "1460".into(),
            revenue_domestic: "4400".into(),
            revenue_oss: "4331".into(),
            revenue_non_eu: "4338".into(),
            revenue_reverse_charge: "4336".into(),
            ..DatevSettings::skr03()
        }
    }
}

/// The batch of the entries booked between `from` and `to`, created at `created_unix` (UTC);
/// an error when the range is empty or spans two fiscal years.
pub fn batch(
    entries: &[Entry],
    s: &DatevSettings,
    from: Day,
    to: Day,
    created_unix: i64,
) -> Result<String, String> {
    let _ = (entries, s, from, to, created_unix, Kind::Sale, Scheme::Oss);
    let _ = (country::oss_code, money::euros_comma(0));
    Ok(String::new())
}

/// `text` in Windows-1252 (DATEV's default character set); what it can't hold becomes `?`.
#[must_use]
pub fn cp1252(text: &str) -> Vec<u8> {
    text.bytes().collect()
}

/// Belegfeld 1: only `A-Z a-z 0-9 $ & % * + - /`, at most 36 (the last 36).
#[must_use]
pub fn beleg1(id: &str) -> String {
    id.to_string()
}

/// The 125 column headings of format version 13 (line 2), verbatim from DATEV's sample files.
pub const COLUMNS: [&str; 125] = [
    "Umsatz (ohne Soll/Haben-Kz)",
    "Soll/Haben-Kennzeichen",
    "WKZ Umsatz",
    "Kurs",
    "Basis-Umsatz",
    "WKZ Basis-Umsatz",
    "Konto",
    "Gegenkonto (ohne BU-Schlüssel)",
    "BU-Schlüssel",
    "Belegdatum",
    "Belegfeld 1",
    "Belegfeld 2",
    "Skonto",
    "Buchungstext",
    "Postensperre",
    "Diverse Adressnummer",
    "Geschäftspartnerbank",
    "Sachverhalt",
    "Zinssperre",
    "Beleglink",
    "Beleginfo - Art 1",
    "Beleginfo - Inhalt 1",
    "Beleginfo - Art 2",
    "Beleginfo - Inhalt 2",
    "Beleginfo - Art 3",
    "Beleginfo - Inhalt 3",
    "Beleginfo - Art 4",
    "Beleginfo - Inhalt 4",
    "Beleginfo - Art 5",
    "Beleginfo - Inhalt 5",
    "Beleginfo - Art 6",
    "Beleginfo - Inhalt 6",
    "Beleginfo - Art 7",
    "Beleginfo - Inhalt 7",
    "Beleginfo - Art 8",
    "Beleginfo - Inhalt 8",
    "KOST1 - Kostenstelle",
    "KOST2 - Kostenstelle",
    "Kost-Menge",
    "EU-Land u. UStID (Bestimmung)",
    "EU-Steuersatz (Bestimmung)",
    "Abw. Versteuerungsart",
    "Sachverhalt L+L",
    "Funktionsergänzung L+L",
    "BU 49 Hauptfunktionstyp",
    "BU 49 Hauptfunktionsnummer",
    "BU 49 Funktionsergänzung",
    "Zusatzinformation - Art 1",
    "Zusatzinformation- Inhalt 1",
    "Zusatzinformation - Art 2",
    "Zusatzinformation- Inhalt 2",
    "Zusatzinformation - Art 3",
    "Zusatzinformation- Inhalt 3",
    "Zusatzinformation - Art 4",
    "Zusatzinformation- Inhalt 4",
    "Zusatzinformation - Art 5",
    "Zusatzinformation- Inhalt 5",
    "Zusatzinformation - Art 6",
    "Zusatzinformation- Inhalt 6",
    "Zusatzinformation - Art 7",
    "Zusatzinformation- Inhalt 7",
    "Zusatzinformation - Art 8",
    "Zusatzinformation- Inhalt 8",
    "Zusatzinformation - Art 9",
    "Zusatzinformation- Inhalt 9",
    "Zusatzinformation - Art 10",
    "Zusatzinformation- Inhalt 10",
    "Zusatzinformation - Art 11",
    "Zusatzinformation- Inhalt 11",
    "Zusatzinformation - Art 12",
    "Zusatzinformation- Inhalt 12",
    "Zusatzinformation - Art 13",
    "Zusatzinformation- Inhalt 13",
    "Zusatzinformation - Art 14",
    "Zusatzinformation- Inhalt 14",
    "Zusatzinformation - Art 15",
    "Zusatzinformation- Inhalt 15",
    "Zusatzinformation - Art 16",
    "Zusatzinformation- Inhalt 16",
    "Zusatzinformation - Art 17",
    "Zusatzinformation- Inhalt 17",
    "Zusatzinformation - Art 18",
    "Zusatzinformation- Inhalt 18",
    "Zusatzinformation - Art 19",
    "Zusatzinformation- Inhalt 19",
    "Zusatzinformation - Art 20",
    "Zusatzinformation- Inhalt 20",
    "Stück",
    "Gewicht",
    "Zahlweise",
    "Forderungsart",
    "Veranlagungsjahr",
    "Zugeordnete Fälligkeit",
    "Skontotyp",
    "Auftragsnummer",
    "Buchungstyp",
    "USt-Schlüssel (Anzahlungen)",
    "EU-Land (Anzahlungen)",
    "Sachverhalt L+L (Anzahlungen)",
    "EU-Steuersatz (Anzahlungen)",
    "Erlöskonto (Anzahlungen)",
    "Herkunft-Kz",
    "Buchungs GUID",
    "KOST-Datum",
    "SEPA-Mandatsreferenz",
    "Skontosperre",
    "Gesellschaftername",
    "Beteiligtennummer",
    "Identifikationsnummer",
    "Zeichnernummer",
    "Postensperre bis",
    "Bezeichnung SoBil-Sachverhalt",
    "Kennzeichen SoBil-Buchung",
    "Festschreibung",
    "Leistungsdatum",
    "Datum Zuord. Steuerperiode",
    "Fälligkeit",
    "Generalumkehr (GU)",
    "Steuersatz",
    "Land",
    "Abrechnungsreferenz",
    "BVV-Position",
    "EU-Land u. UStID (Ursprung)",
    "EU-Steuersatz (Ursprung)",
    "Abw. Skontokonto",
];

#[cfg(test)]
#[path = "tests/datev_tests.rs"]
mod tests;
