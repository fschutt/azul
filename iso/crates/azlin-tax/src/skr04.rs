//! The accounts of the books: DATEV's SKR 04 (Abschlussgliederungsprinzip), the 2026 edition.
//!
//! Every number and name here was read from DATEV's "Standardkontenrahmen SKR 04, gültig für
//! 2026" (Art.-Nr. 11175) on 2026-10-15. An account marked automatic (AM revenue, AV purchase)
//! carries its VAT in the account itself, so a DATEV booking on it takes no tax key. Only the
//! accounts the books use are listed; the rest of the chart stays DATEV's.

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

#[cfg(test)]
#[path = "tests/skr04_tests.rs"]
mod tests;
