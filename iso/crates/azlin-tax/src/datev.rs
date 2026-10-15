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
use crate::journal::{Entry, Kind};
use crate::ledger::{self, Booking, Tax};
use crate::money;
use crate::skr04;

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
    /// SKR 04: the chart the books are kept in (`crate::skr04`).
    fn default() -> Self {
        DatevSettings::skr04()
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

/// The batch of the sales journal's entries booked between `from` and `to`, created at
/// `created_unix` (UTC); an error when the range runs backwards or spans two fiscal years.
pub fn batch(
    entries: &[Entry],
    s: &DatevSettings,
    from: Day,
    to: Day,
    created_unix: i64,
) -> Result<String, String> {
    bookings_batch(&ledger::sales(entries, s), s, from, to, created_unix)
}

/// The batch of any bookings of the ledger dated `from` to `to`: the sales, the purchases, the
/// write-offs, the closing - the whole books for the advisor's or another program's import.
pub fn bookings_batch(
    bookings: &[Booking],
    s: &DatevSettings,
    from: Day,
    to: Day,
    created_unix: i64,
) -> Result<String, String> {
    if from > to {
        return Err(format!("the batch runs backwards: {from} to {to}"));
    }
    let start = s.fiscal_year_start_month.clamp(1, 12);
    let year = fiscal_year(from, start);
    if fiscal_year(to, start) != year {
        return Err(format!("{from} to {to} spans two fiscal years"));
    }
    let fiscal_start = Day::from_ymd(year, start, 1);
    let mut lines = vec![header(s, fiscal_start, from, to, created_unix)];
    lines.push(COLUMNS.join(";"));
    for b in bookings.iter().filter(|b| from <= b.day && b.day <= to) {
        lines.extend(rows(b, s));
    }
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    Ok(text)
}

/// The calendar year the fiscal year of `day` starts in.
fn fiscal_year(day: Day, start_month: u32) -> i64 {
    let (year, month, _) = day.ymd();
    if month >= start_month {
        year
    } else {
        year - 1
    }
}

/// `YYYYMMDD`.
fn ymd8(day: Day) -> String {
    let (y, m, d) = day.ymd();
    format!("{y:04}{m:02}{d:02}")
}

/// A text field: quoted, quotes doubled.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Line 1 (31 fields).
fn header(s: &DatevSettings, fiscal_start: Day, from: Day, to: Day, created: i64) -> String {
    let secs = created.rem_euclid(86_400);
    let (h, m, sec) = (secs / 3600, secs / 60 % 60, secs % 60);
    let stamp = format!("{}{h:02}{m:02}{sec:02}000", ymd8(Day::from_unix(created)));
    let label: String = s.label.chars().take(30).collect();
    let fields = [
        quote("EXTF"),
        "700".into(),
        "21".into(),
        quote("Buchungsstapel"),
        "13".into(),
        stamp,
        String::new(),
        quote("RE"),
        quote(""),
        quote(""),
        s.berater.clone(),
        s.mandant.clone(),
        ymd8(fiscal_start),
        s.account_length.to_string(),
        ymd8(from),
        ymd8(to),
        quote(&label),
        quote(""),
        "1".into(),
        "0".into(),
        "0".into(),
        quote("EUR"),
        String::new(),
        quote(""),
        String::new(),
        String::new(),
        quote(&s.skr),
        String::new(),
        String::new(),
        quote(""),
        quote(""),
    ];
    fields.join(";")
}

/// DATEV's tax key (BU-Schlüssel) of a booking: none on an automatic account, which carries
/// its VAT itself; 9 / 8 for German input VAT, 3 / 2 for German VAT owed, 94 for a § 13b
/// purchase and 19 for an intra-EU acquisition on an ordinary account, the OSS key of the
/// settings for an OSS sale. The keys for § 13b and the intra-EU acquisition are DATEV's
/// two-digit ones (its three-digit keys name the § 13b case more closely).
fn tax_key(b: &Booking, s: &DatevSettings) -> String {
    let automatic = |account: &str| {
        skr04::automatic(account)
            || [
                &s.revenue_domestic,
                &s.revenue_non_eu,
                &s.revenue_reverse_charge,
            ]
            .iter()
            .any(|a| a.as_str() == account)
    };
    let key = match &b.tax {
        Tax::Oss { .. } => return s.bu_oss.clone(),
        Tax::None | Tax::EuBusiness { .. } | Tax::Foreign { .. } => "",
        Tax::OutputVat { .. } if automatic(&b.credit) => "",
        Tax::OutputVat { rate_permille, .. } => {
            if *rate_permille == 70 {
                "2"
            } else {
                "3"
            }
        }
        Tax::InputVat { .. } if automatic(&b.debit) => "",
        Tax::InputVat { rate_permille, .. } => {
            if *rate_permille == 70 {
                "8"
            } else {
                "9"
            }
        }
        Tax::ReverseCharge { .. } if automatic(&b.debit) => "",
        Tax::ReverseCharge { .. } => "94",
        Tax::EuAcquisition if automatic(&b.debit) => "",
        Tax::EuAcquisition => "19",
    };
    key.to_string()
}

/// The DATEV lines of a booking: one, or for a sale with foreign VAT two - its net to the revenue
/// and its VAT to the account it is owed on, since no DATEV key carries a VAT outside the EU.
#[must_use]
pub fn rows(b: &Booking, s: &DatevSettings) -> Vec<String> {
    let Tax::Foreign { vat, .. } = &b.tax else {
        return vec![booking_row(b, s)];
    };
    let sign = if b.amount < 0 { -1 } else { 1 };
    let v = vat.abs() * sign;
    let net = Booking {
        amount: b.amount - v,
        tax: Tax::None,
        ..b.clone()
    };
    let owed = Booking {
        credit: skr04::FOREIGN_VAT.to_string(),
        amount: v,
        tax: Tax::None,
        ..b.clone()
    };
    vec![booking_row(&net, s), booking_row(&owed, s)]
}

/// One booking line (125 fields): the amount unsigned with S / H for the debit account (Konto),
/// the credit account as Gegenkonto, the tax key, the day as DDMM, the voucher, the text, and for
/// the EU the country and rate (OSS) or the buyer's VAT ID.
#[must_use]
pub fn booking_row(b: &Booking, s: &DatevSettings) -> String {
    let mut f = vec![String::new(); COLUMNS.len()];
    f[0] = money::euros_comma(b.amount);
    f[1] = quote(if b.amount < 0 { "H" } else { "S" });
    f[2] = quote("EUR");
    f[6].clone_from(&b.debit);
    f[7].clone_from(&b.credit);
    f[8] = quote(&tax_key(b, s));
    let (_, month, day) = b.day.ymd();
    f[9] = format!("{day:02}{month:02}");
    f[10] = quote(&beleg1(&b.doc));
    let text: String = b
        .text
        .replace(['\r', '\n', '\t'], " ")
        .chars()
        .take(60)
        .collect();
    f[13] = quote(&text);
    match &b.tax {
        Tax::Oss {
            country,
            rate_permille,
            ..
        } => {
            f[39] = quote(&country::oss_code(*country));
            f[40] = money::rate_text_comma(*rate_permille);
        }
        Tax::EuBusiness { vat_id } => f[39] = quote(vat_id),
        _ => {}
    }
    f.join(";")
}

/// The provider's (or method's) clearing account, else the default.
pub(crate) fn clearing_account(e: &Entry, s: &DatevSettings) -> String {
    let names = [e.provider.as_deref(), e.method.as_deref()];
    s.clearing_by_provider
        .iter()
        .find(|(name, _)| names.contains(&Some(name.as_str())))
        .map(|(_, account)| account.clone())
        .unwrap_or_else(|| s.clearing_account.clone())
}

/// `Azlin Storage 1TB, 12 months FR J42`, `Storno ...` for a reversal; at most 60 characters.
pub(crate) fn booking_text(e: &Entry) -> String {
    let storno = match e.kind {
        Kind::Reversal => "Storno ",
        Kind::Sale | Kind::VoucherSale => "",
    };
    let text = format!("{storno}{} {} J{}", e.service, e.country, e.seq);
    text.replace(['\r', '\n', '\t'], " ")
        .chars()
        .take(60)
        .collect()
}

/// `text` in Windows-1252 (DATEV's default character set); what it can't hold becomes `?`.
#[must_use]
pub fn cp1252(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match u32::from(c) {
            0..=0x7f | 0xa0..=0xff => u32::from(c) as u8,
            _ => CP1252_80_9F
                .iter()
                .position(|h| *h == c)
                .map_or(b'?', |i| 0x80 + i as u8),
        })
        .collect()
}

/// Windows-1252's 0x80 ..= 0x9F; U+FFFF marks the five unassigned bytes.
const CP1252_80_9F: [char; 32] = [
    '\u{20ac}', '\u{ffff}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{ffff}', '\u{017d}', '\u{ffff}',
    '\u{ffff}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\u{ffff}', '\u{017e}', '\u{0178}',
];

/// Belegfeld 1: only `A-Z a-z 0-9 $ & % * + - /`, at most 36 (the last 36).
#[must_use]
pub fn beleg1(id: &str) -> String {
    let allowed = |c: &char| c.is_ascii_alphanumeric() || "$&%*+-/".contains(*c);
    let kept: Vec<char> = id.chars().filter(allowed).collect();
    kept[kept.len().saturating_sub(36)..].iter().collect()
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
