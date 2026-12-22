//! The accounts of the books: DATEV's SKR 04 (Abschlussgliederungsprinzip), the 2026 edition.
//!
//! Every number and name here was read from DATEV's "Standardkontenrahmen SKR 04, gültig für
//! 2026" (Art.-Nr. 11175) on 2026-10-15. An account marked automatic (AM revenue, AV purchase)
//! carries its VAT in the account itself, so a DATEV booking on it takes no tax key. Only the
//! accounts the books use are listed; the rest of the chart stays DATEV's.

use serde::Serialize;

// ---- fixed assets ----

/// EDV-Software.
pub const SOFTWARE: &str = "0135";
/// Sonstige Betriebs- und Geschäftsausstattung: servers, disks, network gear.
pub const EQUIPMENT: &str = "0690";
/// Geringwertige Wirtschaftsgüter (§ 6 (2) EStG).
pub const GWG: &str = "0670";
/// Wirtschaftsgüter (Sammelposten, § 6 (2a) EStG).
pub const POOL: &str = "0675";

// ---- current assets ----

/// Forderungen aus Lieferungen und Leistungen.
pub const RECEIVABLES: &str = "1200";
/// Abziehbare Vorsteuer 7 %.
pub const INPUT_VAT_7: &str = "1401";
/// Abziehbare Vorsteuer aus innergemeinschaftlichem Erwerb 19 %.
pub const INPUT_VAT_EU_GOODS: &str = "1404";
/// Abziehbare Vorsteuer 19 %.
pub const INPUT_VAT_19: &str = "1406";
/// Abziehbare Vorsteuer nach § 13b UStG 19 %.
pub const INPUT_VAT_13B: &str = "1407";
/// Geldtransit: the payment providers' balances before a payout reaches the bank.
pub const CLEARING: &str = "1460";
/// Kasse.
pub const CASH: &str = "1600";
/// Bank.
pub const BANK: &str = "1800";

// ---- equity ----

/// Gezeichnetes Kapital (the UG's Stammkapital).
pub const SUBSCRIBED_CAPITAL: &str = "2900";
/// Kapitalrücklage.
pub const CAPITAL_RESERVE: &str = "2920";
/// Gesetzliche Rücklage: the UG's reserve of § 5a (3) GmbHG.
pub const LEGAL_RESERVE: &str = "2930";
/// Gewinnvortrag vor Verwendung.
pub const PROFIT_CARRIED: &str = "2970";
/// Verlustvortrag vor Verwendung.
pub const LOSS_CARRIED: &str = "2978";

// ---- provisions and liabilities ----

/// Steuerrückstellungen.
pub const TAX_PROVISIONS: &str = "3020";
/// Gewerbesteuerrückstellung nach § 4 Abs. 5b EStG.
pub const TRADE_TAX_PROVISION: &str = "3035";
/// Körperschaftsteuerrückstellung (with the solidarity surcharge).
pub const CORP_TAX_PROVISION: &str = "3040";
/// Sonstige Rückstellungen.
pub const OTHER_PROVISIONS: &str = "3070";
/// Rückstellungen für Abschluss- und Prüfungskosten.
pub const CLOSING_COST_PROVISION: &str = "3095";
/// Verbindlichkeiten aus Lieferungen und Leistungen.
pub const PAYABLES: &str = "3300";
/// Sonstige Verbindlichkeiten.
pub const OTHER_LIABILITIES: &str = "3500";
/// Verbindlichkeiten gegenüber Gesellschaftern.
pub const SHAREHOLDER_LIABILITIES: &str = "3510";
/// Umsatzsteuer 7 %.
pub const OUTPUT_VAT_7: &str = "3801";
/// Umsatzsteuer aus innergemeinschaftlichem Erwerb 19 %.
pub const OUTPUT_VAT_EU_GOODS: &str = "3804";
/// Umsatzsteuer 19 %.
pub const OUTPUT_VAT_19: &str = "3806";
/// Umsatzsteuer aus im anderen EU-Land steuerpflichtigen sonstigen Leistungen: the OSS VAT owed
/// to the BZSt.
pub const OUTPUT_VAT_OSS: &str = "3818";
/// Umsatzsteuer-Vorauszahlungen: what the UStVAs paid.
pub const VAT_PREPAYMENTS: &str = "3820";
/// Umsatzsteuer nach § 13b UStG 19 %.
pub const OUTPUT_VAT_13B: &str = "3837";
/// Sonstige Verbindlichkeiten, used for the VAT owed to a tax authority outside the EU where we
/// are registered (the UK's VAT): SKR 04 has no account of its own for it.
pub const FOREIGN_VAT: &str = "3500";

// ---- revenue ----

/// Erlöse aus im anderen EU-Land steuerpflichtigen elektronischen Dienstleistungen (the OSS).
pub const REVENUE_OSS: &str = "4331";
/// Erlöse aus im anderen EU-Land steuerpflichtigen sonstigen Leistungen, für die der
/// Leistungsempfänger die Umsatzsteuer schuldet (AM).
pub const REVENUE_REVERSE_CHARGE: &str = "4336";
/// Erlöse aus im Drittland steuerbaren Leistungen, im Inland nicht steuerbare Umsätze (AM).
pub const REVENUE_NON_EU: &str = "4338";
/// Erlöse 19 % USt (AM).
pub const REVENUE_19: &str = "4400";
/// Sonstige betriebliche Erträge.
pub const OTHER_INCOME: &str = "4830";
/// Erlöse aus Verkäufen Sachanlagevermögen 19 % USt (bei Buchgewinn) (AM).
pub const ASSET_SALE_GAIN: &str = "4845";
/// Anlagenabgänge Sachanlagen (Restbuchwert bei Buchgewinn).
pub const ASSET_OUT_GAIN: &str = "4855";

// ---- purchases ----

/// Fremdleistungen 19 % Vorsteuer (AV): services bought in Germany that the product runs on.
pub const SERVICES_19: &str = "5906";
/// Innergemeinschaftlicher Erwerb 19 % Vorsteuer und 19 % Umsatzsteuer (AV).
pub const EU_GOODS_19: &str = "5425";
/// Sonstige Leistungen eines im anderen EU-Land ansässigen Unternehmers 19 % Vorsteuer und 19 %
/// Umsatzsteuer (AV): § 13b (1) UStG.
pub const SERVICES_EU_13B: &str = "5923";
/// Leistungen eines im Ausland ansässigen Unternehmers 19 % Vorsteuer und 19 % Umsatzsteuer (AV):
/// § 13b (2) Nr. 1 UStG.
pub const SERVICES_FOREIGN_13B: &str = "5925";
/// Fremdleistungen (no VAT on them).
pub const SERVICES: &str = "5900";

// ---- expenses ----

/// Abschreibungen auf Sachanlagen.
pub const DEPRECIATION: &str = "6220";
/// Sofortabschreibungen geringwertiger Wirtschaftsgüter.
pub const DEPRECIATION_GWG: &str = "6260";
/// Abschreibungen auf den Sammelposten Wirtschaftsgüter.
pub const DEPRECIATION_POOL: &str = "6264";
/// Sonstige betriebliche Aufwendungen.
pub const OTHER_EXPENSES: &str = "6300";
/// Versicherungen.
pub const INSURANCE: &str = "6400";
/// Beiträge (IHK).
pub const DUES: &str = "6420";
/// Sonstige Abgaben (register and publication fees).
pub const LEVIES: &str = "6430";
/// Reparaturen und Instandhaltung von anderen Anlagen und Betriebs- und Geschäftsausstattung: a
/// replacement disk.
pub const REPAIRS: &str = "6485";
/// Wartungskosten für Hard- und Software.
pub const MAINTENANCE: &str = "6495";
/// Werbekosten.
pub const ADVERTISING: &str = "6600";
/// Internetkosten: domains.
pub const INTERNET: &str = "6810";
/// Bürobedarf.
pub const OFFICE: &str = "6815";
/// Rechts- und Beratungskosten: the notary.
pub const LEGAL: &str = "6825";
/// Abschluss- und Prüfungskosten.
pub const CLOSING_COSTS: &str = "6827";
/// Buchführungskosten.
pub const BOOKKEEPING: &str = "6830";
/// Mieten für Einrichtungen (bewegliche Wirtschaftsgüter).
pub const RENT_EQUIPMENT: &str = "6835";
/// Aufwendungen für die zeitlich befristete Überlassung von Rechten (Lizenzen, Konzessionen).
pub const LICENCES: &str = "6837";
/// Nebenkosten des Geldverkehrs: bank and payment fees.
pub const BANK_FEES: &str = "6855";
/// Nicht abziehbare Vorsteuer: foreign VAT a supplier charged that the UStVA cannot deduct.
pub const NON_DEDUCTIBLE_VAT: &str = "6860";
/// Erlöse aus Verkäufen Sachanlagevermögen 19 % USt (bei Buchverlust) (AM).
pub const ASSET_SALE_LOSS: &str = "6885";
/// Anlagenabgänge Sachanlagen (Restbuchwert bei Buchverlust).
pub const ASSET_OUT_LOSS: &str = "6895";

// ---- financial result and taxes ----

/// Sonstige Zinsen und ähnliche Erträge.
pub const INTEREST_INCOME: &str = "7100";
/// Zinsen und ähnliche Aufwendungen.
pub const INTEREST_EXPENSE: &str = "7300";
/// Körperschaftsteuer.
pub const CORP_TAX: &str = "7600";
/// Solidaritätszuschlag.
pub const SOLIDARITY: &str = "7608";
/// Gewerbesteuer.
pub const TRADE_TAX: &str = "7610";

// ---- opening balances ----

/// Saldenvorträge, Sachkonten: the other side of the opening balance.
pub const OPENING: &str = "9000";

/// How an account carries VAT by itself (DATEV's automatic accounts): a booking on it is gross
/// (or net for the reverse charge) and takes no tax key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Auto {
    /// An ordinary account: the booking says its VAT.
    No,
    /// AM: revenue with 19 % VAT in it.
    Revenue19,
    /// AM: revenue without German VAT (taxable abroad, or reverse-charged by the buyer).
    RevenueNoVat,
    /// AV: a purchase with 19 % input VAT in it.
    Purchase19,
    /// AV: a § 13b or intra-EU purchase: 19 % owed and deducted.
    ReverseCharge19,
}

/// One account of the chart: its number, DATEV's name, and whether it is automatic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Account {
    pub number: &'static str,
    pub name: &'static str,
    pub auto: Auto,
}

const fn acct(number: &'static str, name: &'static str, auto: Auto) -> Account {
    Account { number, name, auto }
}

/// The accounts the books use, with DATEV's names (SKR 04, 2026).
pub const CHART: &[Account] = &[
    acct(SOFTWARE, "EDV-Software", Auto::No),
    acct(GWG, "Geringwertige Wirtschaftsgüter", Auto::No),
    acct(POOL, "Wirtschaftsgüter (Sammelposten)", Auto::No),
    acct(EQUIPMENT, "Sonstige Betriebs- und Geschäftsausstattung", Auto::No),
    acct(RECEIVABLES, "Forderungen aus Lieferungen und Leistungen", Auto::No),
    acct(INPUT_VAT_7, "Abziehbare Vorsteuer 7 %", Auto::No),
    acct(INPUT_VAT_EU_GOODS, "Abziehbare Vorsteuer aus innergemeinschaftlichem Erwerb 19 %", Auto::No),
    acct(INPUT_VAT_19, "Abziehbare Vorsteuer 19 %", Auto::No),
    acct(INPUT_VAT_13B, "Abziehbare Vorsteuer nach § 13b UStG 19 %", Auto::No),
    acct(CLEARING, "Geldtransit", Auto::No),
    acct(CASH, "Kasse", Auto::No),
    acct(BANK, "Bank", Auto::No),
    acct(SUBSCRIBED_CAPITAL, "Gezeichnetes Kapital", Auto::No),
    acct(CAPITAL_RESERVE, "Kapitalrücklage", Auto::No),
    acct(LEGAL_RESERVE, "Gesetzliche Rücklage", Auto::No),
    acct(PROFIT_CARRIED, "Gewinnvortrag vor Verwendung", Auto::No),
    acct(LOSS_CARRIED, "Verlustvortrag vor Verwendung", Auto::No),
    acct(TAX_PROVISIONS, "Steuerrückstellungen", Auto::No),
    acct(TRADE_TAX_PROVISION, "Gewerbesteuerrückstellung nach § 4 Abs. 5b EStG", Auto::No),
    acct(CORP_TAX_PROVISION, "Körperschaftsteuerrückstellung", Auto::No),
    acct(OTHER_PROVISIONS, "Sonstige Rückstellungen", Auto::No),
    acct(CLOSING_COST_PROVISION, "Rückstellungen für Abschluss- und Prüfungskosten", Auto::No),
    acct(PAYABLES, "Verbindlichkeiten aus Lieferungen und Leistungen", Auto::No),
    acct(OTHER_LIABILITIES, "Sonstige Verbindlichkeiten", Auto::No),
    acct(SHAREHOLDER_LIABILITIES, "Verbindlichkeiten gegenüber Gesellschaftern", Auto::No),
    acct(OUTPUT_VAT_7, "Umsatzsteuer 7 %", Auto::No),
    acct(OUTPUT_VAT_EU_GOODS, "Umsatzsteuer aus innergemeinschaftlichem Erwerb 19 %", Auto::No),
    acct(OUTPUT_VAT_19, "Umsatzsteuer 19 %", Auto::No),
    acct(
        OUTPUT_VAT_OSS,
        "Umsatzsteuer aus im anderen EU-Land steuerpflichtigen sonstigen Leistungen/Werklieferungen",
        Auto::No,
    ),
    acct(VAT_PREPAYMENTS, "Umsatzsteuer-Vorauszahlungen", Auto::No),
    acct(OUTPUT_VAT_13B, "Umsatzsteuer nach § 13b UStG 19 %", Auto::No),
    acct(
        REVENUE_OSS,
        "Erlöse aus im anderen EU-Land steuerpflichtigen elektronischen Dienstleistungen",
        Auto::No,
    ),
    acct(
        REVENUE_REVERSE_CHARGE,
        "Erlöse aus im anderen EU-Land steuerpflichtigen sonstigen Leistungen, für die der Leistungsempfänger die Umsatzsteuer schuldet",
        Auto::RevenueNoVat,
    ),
    acct(
        REVENUE_NON_EU,
        "Erlöse aus im Drittland steuerbaren Leistungen, im Inland nicht steuerbare Umsätze",
        Auto::RevenueNoVat,
    ),
    acct(REVENUE_19, "Erlöse 19 % USt", Auto::Revenue19),
    acct(OTHER_INCOME, "Sonstige betriebliche Erträge", Auto::No),
    acct(
        ASSET_SALE_GAIN,
        "Erlöse aus Verkäufen Sachanlagevermögen 19 % USt (bei Buchgewinn)",
        Auto::Revenue19,
    ),
    acct(ASSET_OUT_GAIN, "Anlagenabgänge Sachanlagen (Restbuchwert bei Buchgewinn)", Auto::No),
    acct(EU_GOODS_19, "Innergemeinschaftlicher Erwerb 19 % Vorsteuer und 19 % Umsatzsteuer", Auto::ReverseCharge19),
    acct(SERVICES, "Fremdleistungen", Auto::No),
    acct(SERVICES_19, "Fremdleistungen 19 % Vorsteuer", Auto::Purchase19),
    acct(
        SERVICES_EU_13B,
        "Sonstige Leistungen eines im anderen EU-Land ansässigen Unternehmers 19 % Vorsteuer und 19 % Umsatzsteuer",
        Auto::ReverseCharge19,
    ),
    acct(
        SERVICES_FOREIGN_13B,
        "Leistungen eines im Ausland ansässigen Unternehmers 19 % Vorsteuer und 19 % Umsatzsteuer",
        Auto::ReverseCharge19,
    ),
    acct(DEPRECIATION, "Abschreibungen auf Sachanlagen", Auto::No),
    acct(DEPRECIATION_GWG, "Sofortabschreibungen geringwertiger Wirtschaftsgüter", Auto::No),
    acct(DEPRECIATION_POOL, "Abschreibungen auf den Sammelposten Wirtschaftsgüter", Auto::No),
    acct(OTHER_EXPENSES, "Sonstige betriebliche Aufwendungen", Auto::No),
    acct(INSURANCE, "Versicherungen", Auto::No),
    acct(DUES, "Beiträge", Auto::No),
    acct(LEVIES, "Sonstige Abgaben", Auto::No),
    acct(
        REPAIRS,
        "Reparaturen und Instandhaltung von anderen Anlagen und Betriebs- und Geschäftsausstattung",
        Auto::No,
    ),
    acct(MAINTENANCE, "Wartungskosten für Hard- und Software", Auto::No),
    acct(ADVERTISING, "Werbekosten", Auto::No),
    acct(INTERNET, "Internetkosten", Auto::No),
    acct(OFFICE, "Bürobedarf", Auto::No),
    acct(LEGAL, "Rechts- und Beratungskosten", Auto::No),
    acct(CLOSING_COSTS, "Abschluss- und Prüfungskosten", Auto::No),
    acct(BOOKKEEPING, "Buchführungskosten", Auto::No),
    acct(RENT_EQUIPMENT, "Mieten für Einrichtungen (bewegliche Wirtschaftsgüter)", Auto::No),
    acct(
        LICENCES,
        "Aufwendungen für die zeitlich befristete Überlassung von Rechten (Lizenzen, Konzessionen)",
        Auto::No,
    ),
    acct(BANK_FEES, "Nebenkosten des Geldverkehrs", Auto::No),
    acct(NON_DEDUCTIBLE_VAT, "Nicht abziehbare Vorsteuer", Auto::No),
    acct(
        ASSET_SALE_LOSS,
        "Erlöse aus Verkäufen Sachanlagevermögen 19 % USt (bei Buchverlust)",
        Auto::Revenue19,
    ),
    acct(ASSET_OUT_LOSS, "Anlagenabgänge Sachanlagen (Restbuchwert bei Buchverlust)", Auto::No),
    acct(INTEREST_INCOME, "Sonstige Zinsen und ähnliche Erträge", Auto::No),
    acct(INTEREST_EXPENSE, "Zinsen und ähnliche Aufwendungen", Auto::No),
    acct(CORP_TAX, "Körperschaftsteuer", Auto::No),
    acct(SOLIDARITY, "Solidaritätszuschlag", Auto::No),
    acct(TRADE_TAX, "Gewerbesteuer", Auto::No),
    acct(OPENING, "Saldenvorträge, Sachkonten", Auto::No),
];

/// The chart's entry for `number`.
#[must_use]
pub fn account(number: &str) -> Option<&'static Account> {
    CHART.iter().find(|a| a.number == number)
}

/// DATEV's name of `number`, or "Konto <number>" for one the chart does not list.
#[must_use]
pub fn name(number: &str) -> String {
    account(number).map_or_else(|| format!("Konto {number}"), |a| a.name.to_string())
}

/// Whether a booking on `number` takes no tax key (DATEV's AM / AV accounts).
#[must_use]
pub fn automatic(number: &str) -> bool {
    account(number).is_some_and(|a| a.auto != Auto::No)
}

/// Where an account's balance goes in the annual statements. SKR 04 is ordered like the balance
/// sheet and the income statement (Abschlussgliederungsprinzip), so the number's range decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    // balance sheet, assets
    IntangibleAssets,
    TangibleAssets,
    FinancialAssets,
    Inventory,
    TradeReceivables,
    OtherAssets,
    Securities,
    Cash,
    PrepaidExpenses,
    // balance sheet, equity and liabilities
    Equity,
    Provisions,
    Liabilities,
    DeferredIncome,
    // income statement
    Revenue,
    OtherIncome,
    Material,
    Personnel,
    Depreciation,
    OtherExpenses,
    FinancialIncome,
    FinancialExpenses,
    IncomeTaxes,
    OtherTaxes,
    // neither: opening balances and statistics
    Statistical,
}

impl Section {
    /// Whether the section belongs to the balance sheet (else the income statement or neither).
    #[must_use]
    pub fn balance_sheet(self) -> bool {
        self <= Section::DeferredIncome
    }

    /// Whether the section belongs to the income statement.
    #[must_use]
    pub fn income_statement(self) -> bool {
        self >= Section::Revenue && self <= Section::OtherTaxes
    }
}

/// The section of `number` (four digits), by SKR 04's ranges; `None` for anything else.
#[must_use]
pub fn section(number: &str) -> Option<Section> {
    if number.len() != 4 {
        return None;
    }
    let n: u32 = number.parse().ok()?;
    Some(match n {
        0..=99 => Section::OtherAssets,
        100..=199 => Section::IntangibleAssets,
        200..=899 => Section::TangibleAssets,
        900..=999 => Section::FinancialAssets,
        1000..=1199 => Section::Inventory,
        1200..=1299 => Section::TradeReceivables,
        1300..=1499 => Section::OtherAssets,
        1500..=1599 => Section::Securities,
        1600..=1899 => Section::Cash,
        1900..=1999 => Section::PrepaidExpenses,
        2000..=2999 => Section::Equity,
        3000..=3099 => Section::Provisions,
        3100..=3899 => Section::Liabilities,
        3900..=3999 => Section::DeferredIncome,
        4000..=4799 => Section::Revenue,
        4800..=4999 => Section::OtherIncome,
        5000..=5999 => Section::Material,
        6000..=6199 => Section::Personnel,
        6200..=6299 => Section::Depreciation,
        6300..=6999 => Section::OtherExpenses,
        7000..=7299 => Section::FinancialIncome,
        7300..=7599 => Section::FinancialExpenses,
        7600..=7649 => Section::IncomeTaxes,
        7650..=7699 => Section::OtherTaxes,
        _ => Section::Statistical,
    })
}

/// Whether `number` is a VAT account (input VAT, VAT owed, the prepayments): the balance sheet
/// nets them into one receivable or one liability.
#[must_use]
pub fn vat_account(number: &str) -> bool {
    let Ok(n) = number.parse::<u32>() else {
        return false;
    };
    (1400..=1439).contains(&n) || (3800..=3869).contains(&n)
}

#[cfg(test)]
#[path = "tests/skr04_tests.rs"]
mod tests;
