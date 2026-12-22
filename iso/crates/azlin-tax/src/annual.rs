//! The year's other filings: the annual VAT return, the corporate and trade tax returns (their
//! figures, line by line, as the forms ask), the deposit of the balance sheet with the
//! Unternehmensregister, and the checklist of the one-time Transparenzregister entry.
//!
//! The figures come from the year-end ([`crate::yearend`]); what the operator still does by hand
//! is said with each: the forms' ERiC XML (Feldkennungen of KSt 1, GewSt 1 A, USt 2 A) is part of
//! ELSTER's developer package and not built here, so these returns are typed into Mein ELSTER
//! from the lines below until the ERiC path exists.

use serde::Serialize;

use crate::day::{Day, Period};
use crate::elster::{escape, Company};
use crate::journal::Entry;
use crate::money::{self, Cents};
use crate::purchases::{self, Invoice};
use crate::returns::{self, Ustva};
use crate::yearend::{self, YearEnd};

/// One line of a return as the operator types it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// Where it goes on the form.
    pub label: String,
    /// The amount, as the form wants it (euros with cents, or whole euros).
    pub value: String,
}

fn line(label: &str, value: String) -> Line {
    Line {
        label: label.to_string(),
        value,
    }
}

/// The annual VAT return.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VatAnnual {
    pub year: i64,
    /// The year's figures, Kennzahl by Kennzahl (the annual form uses the UStVA's numbers).
    pub ustva: Ustva,
    /// What the year's UStVAs paid (their Kz 83 as filed).
    pub prepaid_cents: Cents,
    /// What is still owed (negative: refunded).
    pub remaining_cents: Cents,
}

/// The annual VAT return of `year`: the sales of `entries`, the purchases of `invoices`, against
/// `prepaid` (the year's UStVAs as filed).
#[must_use]
pub fn vat_annual(entries: &[Entry], invoices: &[Invoice], year: i64, prepaid: Cents) -> VatAnnual {
    let period = Period::Year(year);
    let purchases = purchases::purchase_vat(invoices, period);
    let ustva = returns::ustva_with(entries, period, &purchases, 0);
    VatAnnual {
        year,
        remaining_cents: ustva.kz83_cents - prepaid,
        ustva,
        prepaid_cents: prepaid,
    }
}

/// The corporate tax return's figures (KSt 1, with the loss statement).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CorporateTaxReturn {
    pub year: i64,
    /// The surplus of the statements.
    pub net_income_cents: Cents,
    /// Corporate tax, surcharge and trade tax booked in the year: not deductible (§ 10 Nr. 2
    /// KStG, § 4 (5b) EStG), so added back.
    pub non_deductible_taxes_cents: Cents,
    /// The income before the loss deduction.
    pub income_cents: Cents,
    pub loss_used_cents: Cents,
    pub taxable_income_euros: i64,
    pub corporate_tax_cents: Cents,
    pub solidarity_cents: Cents,
    pub prepaid_cents: Cents,
    /// What the assessment will ask for (negative: refunded).
    pub remaining_cents: Cents,
    /// The loss carried into the next year (the statement of § 10d (4) EStG).
    pub loss_carried_cents: Cents,
    pub lines: Vec<Line>,
}

/// The corporate tax return of the closed year `ye`.
#[must_use]
pub fn corporate_tax_return(ye: &YearEnd) -> CorporateTaxReturn {
    let t = &ye.taxes;
    let income = t.profit_before_tax_cents;
    let taxes = income - ye.net_income_cents;
    let due = t.corporate_tax_cents + t.solidarity_cents;
    let remaining = due - t.corporate_prepaid_cents;
    let lines = vec![
        line(
            "Jahresüberschuss / Jahresfehlbetrag",
            money::euros(ye.net_income_cents),
        ),
        line(
            "Hinzurechnung: nicht abziehbare Steuern (KSt, SolZ, GewSt)",
            money::euros(taxes),
        ),
        line("Einkommen vor Verlustabzug", money::euros(income)),
        line("Verlustabzug (§ 10d EStG)", money::euros(t.loss_used_cents)),
        line(
            "zu versteuerndes Einkommen (volle Euro)",
            t.taxable_income_euros.to_string(),
        ),
        line(
            &format!(
                "Körperschaftsteuer {} %",
                yearend::corporate_tax_permille(ye.year) / 10
            ),
            money::euros(t.corporate_tax_cents),
        ),
        line(
            "Solidaritätszuschlag 5,5 %",
            money::euros(t.solidarity_cents),
        ),
        line(
            "Vorauszahlungen (KSt und SolZ)",
            money::euros(t.corporate_prepaid_cents),
        ),
        line("Abschlusszahlung / Erstattung", money::euros(remaining)),
        line(
            "verbleibender Verlustvortrag zum Jahresende",
            money::euros(t.loss_carried_cents),
        ),
    ];
    CorporateTaxReturn {
        year: ye.year,
        net_income_cents: ye.net_income_cents,
        non_deductible_taxes_cents: taxes,
        income_cents: income,
        loss_used_cents: t.loss_used_cents,
        taxable_income_euros: t.taxable_income_euros,
        corporate_tax_cents: t.corporate_tax_cents,
        solidarity_cents: t.solidarity_cents,
        prepaid_cents: t.corporate_prepaid_cents,
        remaining_cents: remaining,
        loss_carried_cents: t.loss_carried_cents,
        lines,
    }
}

/// The trade tax return's figures (GewSt 1 A, with the trade loss statement).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TradeTaxReturn {
    pub year: i64,
    /// The profit as the corporate tax computes it, before the loss deduction.
    pub profit_cents: Cents,
    pub add_backs_cents: Cents,
    /// The trade income, rounded down to whole EUR 100.
    pub trade_income_euros: i64,
    /// The Steuermessbetrag (3.5 %): the tax office sets it, the municipality applies its rate.
    pub base_cents: Cents,
    pub hebesatz_percent: u32,
    pub trade_tax_cents: Cents,
    pub prepaid_cents: Cents,
    pub remaining_cents: Cents,
    pub loss_carried_cents: Cents,
    pub lines: Vec<Line>,
}

/// The trade tax return of the closed year `ye` at the municipality's `hebesatz_percent`.
#[must_use]
pub fn trade_tax_return(ye: &YearEnd, hebesatz_percent: u32) -> TradeTaxReturn {
    let t = &ye.taxes;
    let remaining = t.trade_tax_cents - t.trade_prepaid_cents;
    let lines = vec![
        line(
            "Gewinn aus Gewerbebetrieb (vor Verlustabzug)",
            money::euros(t.profit_before_tax_cents),
        ),
        line(
            "Hinzurechnungen (§ 8 Nr. 1 GewStG)",
            money::euros(t.trade_add_backs_cents),
        ),
        line(
            "Gewerbeertrag, abgerundet auf volle 100 Euro",
            t.trade_income_euros.to_string(),
        ),
        line(
            "Steuermessbetrag (3,5 %)",
            money::euros(t.trade_tax_base_cents),
        ),
        line(
            &format!("Gewerbesteuer (Hebesatz {hebesatz_percent} %)"),
            money::euros(t.trade_tax_cents),
        ),
        line("Vorauszahlungen", money::euros(t.trade_prepaid_cents)),
        line("Abschlusszahlung / Erstattung", money::euros(remaining)),
        line(
            "vortragsfähiger Gewerbeverlust zum Jahresende",
            money::euros(t.trade_loss_carried_cents),
        ),
    ];
    TradeTaxReturn {
        year: ye.year,
        profit_cents: t.profit_before_tax_cents,
        add_backs_cents: t.trade_add_backs_cents,
        trade_income_euros: t.trade_income_euros,
        base_cents: t.trade_tax_base_cents,
        hebesatz_percent,
        trade_tax_cents: t.trade_tax_cents,
        prepaid_cents: t.trade_prepaid_cents,
        remaining_cents: remaining,
        loss_carried_cents: t.trade_loss_carried_cents,
        lines,
    }
}

/// The deposit of a micro company's balance sheet (Hinterlegung, § 326 (2) HGB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deposit {
    pub year: i64,
    /// § 325 (1a) HGB: twelve months after the closing day.
    pub due: Day,
    /// `(key, label, cents)` of the shortened balance sheet, assets then equity and liabilities.
    pub lines: Vec<(String, String, Cents)>,
    /// The statements below the balance sheet that replace the notes.
    pub statements: Vec<String>,
    /// The document to upload or type into the Unternehmensregister's deposit form.
    pub html: String,
}

fn german_date(d: Day) -> String {
    let (y, m, dd) = d.ymd();
    format!("{dd:02}.{m:02}.{y:04}")
}

fn german_euros(c: Cents) -> String {
    let s = money::euros(c);
    let (int, frac) = s.split_once('.').unwrap_or((s.as_str(), "00"));
    let (sign, digits) = match int.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", int),
    };
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    format!("{sign}{grouped},{frac} EUR")
}

/// The deposit of the closed year `ye`: the balance sheet with the lettered items a micro company
/// may stop at (§ 266 (1) Satz 4 HGB), the equity spelled out (§ 42 (1) GmbHG), and below it
/// what replaces the notes (§ 264 (1) Satz 5 HGB) and the company's register data (§ 264 (1a)
/// HGB). No income statement: a micro company deposits the balance sheet only.
#[must_use]
pub fn deposit(ye: &YearEnd, c: &Company) -> Deposit {
    let closing = Day::from_ymd(ye.year, 12, 31);
    let bs = &ye.balance_sheet;
    let shown = |key: &str| key.len() == 1 || (key.starts_with("A.") && key.len() > 2);
    let mut lines: Vec<(String, String, Cents)> = Vec::new();
    for p in &bs.assets {
        if p.key.len() == 1 && (p.cents != 0 || p.key != "E") {
            lines.push((p.key.clone(), p.label.clone(), p.cents));
        }
    }
    for p in &bs.equity_liabilities {
        if shown(&p.key) {
            lines.push((p.key.clone(), p.label.clone(), p.cents));
        }
    }
    let statements = vec![
        "Haftungsverhältnisse (§§ 251, 268 (7) HGB): keine.".to_string(),
        "Vorschüsse und Kredite an Mitglieder der Geschäftsführung (§ 285 Nr. 9 c HGB): keine; \
         Organmitglieder haben keine Vorschüsse oder Kredite erhalten."
            .to_string(),
        format!(
            "{}, Sitz {}, eingetragen beim {} unter {} (§ 264 (1a) HGB).",
            c.name, c.city, c.register_court, c.register_number
        ),
        "Der Jahresabschluss ist nach den für Kleinstkapitalgesellschaften geltenden Vorschriften \
         aufgestellt (§§ 264 (1) Satz 5, 266 (1) Satz 4, 267a HGB)."
            .to_string(),
    ];
    let rows: String = lines
        .iter()
        .map(|(key, label, cents)| {
            format!(
                "<tr><td>{}</td><td>{}</td><td style=\"text-align:right\">{}</td></tr>",
                escape(key),
                escape(label),
                german_euros(*cents)
            )
        })
        .collect();
    let notes: String = statements
        .iter()
        .map(|s| format!("<p>{}</p>", escape(s)))
        .collect();
    let html = format!(
        "<!DOCTYPE html>\n<html lang=\"de\"><head><meta charset=\"utf-8\"><title>{name} - Bilanz {year}</title></head>\
         <body><h1>{name}</h1><p>{street}, {zip} {city}</p>\
         <h2>Bilanz zum {closing}</h2><table>{rows}</table>\
         <p>Summe Aktiva {assets}; Summe Passiva {el}</p>\
         <h3>Angaben unter der Bilanz</h3>{notes}</body></html>\n",
        name = escape(&c.name),
        year = ye.year,
        street = escape(&c.street),
        zip = escape(&c.zip),
        city = escape(&c.city),
        closing = german_date(closing),
        assets = german_euros(bs.total_assets_cents),
        el = german_euros(bs.total_equity_liabilities_cents),
    );
    Deposit {
        year: ye.year,
        due: Day::from_ymd(ye.year + 1, 12, 31),
        lines,
        statements,
        html,
    }
}

/// The one-time Transparenzregister entry: what to enter and where. Nothing of it is stored by
/// the books: the operator types it into the register's own form.
#[must_use]
pub fn transparency_checklist(c: &Company) -> Vec<String> {
    vec![
        "Register at www.transparenzregister.de and open \"Eintragung\" for the company.".into(),
        format!(
            "The company: {} ({} {}).",
            c.name, c.register_court, c.register_number
        ),
        "Each beneficial owner (§ 3 GwG: whoever holds more than 25 % of the shares or votes, or \
         controls the company): first and last name, date of birth, place of residence, all \
         nationalities, and the kind and extent of the interest (§ 19 (1) GwG)."
            .into(),
        "Enter it right after the company is registered, and again whenever an owner or a share \
         changes (§ 20 (1) GwG)."
            .into(),
        "Record it as done in AzCtl with the register's confirmation number; the owners' details \
         are never stored in the books."
            .into(),
    ]
}

#[cfg(test)]
#[path = "tests/annual_tests.rs"]
mod tests;
