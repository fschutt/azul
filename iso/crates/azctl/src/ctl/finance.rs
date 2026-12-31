//! `azctl finance` (iso/docs/PRICES.md §33): Azlin's own VAT from the tax journal - revenue by
//! period and country, the UStVA's Kennzahlen, the OSS return and its BZSt CSV, the DATEV batch
//! for the tax advisor, the evidence check, the rates table and its check against TEDB, the
//! filing calendar with the amounts to pay, the costs, and a revenue-vs-cost projection against
//! the merchants of record.
//!
//! azctl prepares; the operator files and pays (§10: no ERiC, no automatic submission). Everything
//! here reads the payment side only (D37). Not legal or tax advice (§16).

use std::collections::BTreeMap;
use std::path::PathBuf;

use azlin_proto::args;
use azlin_proto::hrana::{HranaError, Row};
use azlin_tax::country::{self, Country};
use azlin_tax::datev::DatevSettings;
use azlin_tax::day::{Day, Period, Quarter};
use azlin_tax::deadlines::{self, Deadline, Filing, FilingSettings};
use azlin_tax::fees::{self, Route};
use azlin_tax::foreign::{self, ForeignStatus};
use azlin_tax::journal::{self, ChainError, Entry, Kind, Scheme};
use azlin_tax::money::{self, Cents};
use azlin_tax::project::{self, Assumptions, Costs, Projection, TierPlan};
use azlin_tax::rates::{self, RateChange};
use azlin_tax::returns::{self, CountrySum, Declared, MonthSum, OssReturn, Ustva};
use azlin_tax::tedb::Difference;
use azlin_tax::threshold::{self, ThresholdStatus};
use azlin_token::tax_settings::{self, Reading, Trust};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use super::providers::{self, Api, Capability};
use azinit::util::now;

// ---- the settings file -----------------------------------------------------------------------

/// `~/.config/azlin/finance.toml`: what the books need besides Turso (no secrets).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FinanceConfig {
    pub filing: FilingConfig,
    pub datev: DatevSettings,
    pub costs: CostConfig,
    pub project: ProjectConfig,
    /// The company the books are of (`[company]`): name, address, tax numbers, register.
    pub company: super::bookkeeping::CompanyConfig,
    /// The cost model (`[model]`): one-time, yearly, monthly fixed, per server, per TB and per
    /// customer costs, for break-even and runway.
    pub model: azlin_tax::costmodel::Model,
    /// The jurisdictions table's file and the exchange rates (`[jurisdictions]`).
    pub jurisdictions: super::abroad::JurisdictionsConfig,
}

/// How the returns are filed (PRICES.md §27).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilingConfig {
    /// Monthly UStVA (a business founded in 2026 files monthly in 2027).
    pub ustva_monthly: bool,
    /// The one-month extension (Dauerfristverlängerung).
    pub extension: bool,
    /// Reverse-charge sales to EU businesses happen (the ZM).
    pub zm: bool,
}

impl Default for FilingConfig {
    fn default() -> Self {
        FilingConfig {
            ustva_monthly: true,
            extension: false,
            zm: false,
        }
    }
}

/// The costs besides the servers azctl reads from the server providers' APIs (PRICES.md §33).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CostConfig {
    /// Monthly costs: Cloudflare, Turso, the overflow's object storage, the domains, ... There is no tax advisor: AzCtl
    /// keeps the books and files the returns itself.
    pub items: Vec<CostItem>,
    /// What a stored TB costs beyond the current fleet (0: the fleet is the cost).
    pub per_tb_month_cents: Cents,
    /// What doing the VAT ourselves costs a year beyond AzCtl's own filings: 0 by default, a
    /// service the operator buys goes here (it is what the merchants of record are compared with).
    pub compliance_yearly_cents: Cents,
    /// Read the servers and their prices from the server providers' APIs.
    pub providers: bool,
    /// Monthly net prices of server types a provider's server list names no price for
    /// (`<type> = 399`).
    pub cloud_types: BTreeMap<String, Cents>,
}

impl Default for CostConfig {
    fn default() -> Self {
        let item = |name: &str| CostItem {
            name: name.to_string(),
            monthly_cents: 0,
        };
        CostConfig {
            items: vec![
                item("Cloudflare"),
                item("Turso"),
                item("Object storage"),
                item("Domains"),
            ],
            per_tb_month_cents: 0,
            compliance_yearly_cents: 0,
            providers: true,
            cloud_types: BTreeMap::new(),
        }
    }
}

/// One monthly cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostItem {
    pub name: String,
    pub monthly_cents: Cents,
}

/// The projection's defaults (`finance project` overrides them per run).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    pub months: u32,
    pub start_subscribers: f64,
    pub new_per_month: f64,
    pub growth: f64,
    pub churn: f64,
    pub yearly_share: f64,
    pub fill: f64,
    /// The country mix's VAT (per mille); none: the journal's last 12 months, else 20 %.
    pub vat_permille: Option<u32>,
    /// The tiers' shares of new subscribers, by tier id (`1TB`); a tier the ladder lacks counts 0.
    pub mix: BTreeMap<String, f64>,
    /// `azlin_tax::fees::Route` names.
    pub route_monthly: String,
    pub route_yearly: String,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        // the storage design's assumed mix of paying users
        let mix = [
            ("100GB", 30.0),
            ("200GB", 15.0),
            ("500GB", 20.0),
            ("1TB", 18.0),
            ("2TB", 10.0),
            ("5TB", 5.0),
            ("10TB", 1.5),
            ("20TB", 0.5),
        ];
        ProjectConfig {
            months: 24,
            start_subscribers: 0.0,
            new_per_month: 50.0,
            growth: 0.05,
            churn: 0.02,
            yearly_share: 0.4,
            fill: 0.3,
            vat_permille: None,
            mix: mix.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            route_monthly: "gocardless_sepa".into(),
            route_yearly: "stripe_card".into(),
        }
    }
}

/// Where the settings file lives.
pub fn config_path() -> PathBuf {
    config::config_dir().join("finance.toml")
}

/// The settings file, or the defaults when there is none.
pub fn load_config() -> anyhow::Result<FinanceConfig> {
    let p = config_path();
    // the defaults only for a file that is not there: a stat that fails would put a document of the books
    // on the default settings and call it done (ARCH30-3)
    let Some(text) = super::look::read_to_string_if_there(&p)? else {
        return Ok(FinanceConfig::default());
    };
    Ok(toml::from_str(&text)?)
}

// ---- what the documents show -----------------------------------------------------------------

/// A journal entry as the documents show it (days as `YYYY-MM-DD`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EntryRow {
    pub seq: i64,
    pub day: String,
    pub kind: String,
    pub checkout_id: String,
    pub country: String,
    pub scheme: String,
    pub rate_permille: u32,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub month: String,
    pub quarter: String,
    pub corrects_period: Option<String>,
    pub evidence: String,
    pub rule: String,
    pub conflict: bool,
    pub service: String,
    pub provider_ref: Option<String>,
    /// What the payer was charged when it was not euros (the currency and its minor units);
    /// `gross_cents` is then the euros its provider settled, and the returns convert this amount
    /// at the law's rates instead. Null for a sale in euros.
    pub charged: Option<journal::Charged>,
}

/// `e` as a row.
pub fn entry_row(e: &Entry) -> EntryRow {
    EntryRow {
        seq: e.seq,
        day: e.day.to_string(),
        kind: e.kind.as_str().to_string(),
        checkout_id: e.checkout_id.clone(),
        country: e.country.to_string(),
        scheme: e.scheme.as_str().to_string(),
        rate_permille: e.rate_permille,
        gross_cents: e.gross,
        net_cents: e.net,
        vat_cents: e.vat,
        month: e.month.to_string(),
        quarter: e.quarter.to_string(),
        corrects_period: e.corrects_period.map(|q| q.to_string()),
        evidence: e.evidence.encode(),
        rule: e.rule.as_str().to_string(),
        conflict: e.conflict,
        service: e.service.clone(),
        provider_ref: e.provider_ref.clone(),
        charged: e.charged.clone(),
    }
}

/// A `tax_filings` row.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FiledRow {
    pub id: i64,
    pub return_kind: String,
    pub period: String,
    /// The figures as filed (the return's JSON).
    pub figures: Value,
    pub journal_seq_to: i64,
    pub filed_day: String,
    pub reference: Option<String>,
    pub paid_day: Option<String>,
    pub note: Option<String>,
}

/// The rows of `filings` that are in effect: for each `(return_kind, period)` the LAST one by
/// position (`load_filings` reads them oldest first; tests build rows with `id: 0`, so the
/// position decides, never the id). `tax_filings` is append-only: a corrected UStVA, and the
/// payment day recorded as a second row, are rows of the same period, and counting both declared
/// an OSS quarter twice, prepaid a month twice and booked its payment twice (REVIEW28 C6-2).
#[must_use]
pub fn filings_in_effect(filings: &[FiledRow]) -> Vec<&FiledRow> {
    filings
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            !filings[i + 1..]
                .iter()
                .any(|g| g.return_kind == f.return_kind && g.period == f.period)
        })
        .map(|(_, f)| f)
        .collect()
}

/// The newest row of `kind` for `period`, if any.
#[must_use]
pub fn newest_filing<'a>(
    filings: &'a [FiledRow],
    kind: &str,
    period: &str,
) -> Option<&'a FiledRow> {
    filings
        .iter()
        .rev()
        .find(|f| f.return_kind == kind && f.period == period)
}

/// What the UStVAs of `year` have prepaid: Kz 83 of the returns in effect. A corrected return
/// replaces the one it corrects, it is not added to it.
#[must_use]
pub fn prepaid_of(filings: &[FiledRow], year: i64) -> Cents {
    let prefix = year.to_string();
    filings_in_effect(filings)
        .into_iter()
        .filter(|f| f.return_kind == "ustva" && f.period.starts_with(&prefix))
        .filter_map(|f| f.figures["kz83_cents"].as_i64())
        .sum()
}

/// What was declared for each member state and quarter: every filed OSS return's lines and the
/// corrections it filed (what a later correction's CSV row needs, PRICES.md §27). A quarter
/// recorded twice counts once, its newest row.
pub fn declared_from(filings: &[FiledRow]) -> Vec<Declared> {
    let mut out = Vec::new();
    for f in filings_in_effect(filings)
        .into_iter()
        .filter(|f| f.return_kind == "oss")
    {
        let Some(quarter) = Quarter::parse(&f.period) else {
            continue;
        };
        for line in f.figures["lines"].as_array().into_iter().flatten() {
            if let Some(country) = line["country"].as_str().and_then(Country::parse) {
                let vat_cents = line["vat_cents"].as_i64().unwrap_or(0);
                out.push(Declared {
                    country,
                    quarter,
                    vat_cents,
                });
            }
        }
        for c in f.figures["corrections"].as_array().into_iter().flatten() {
            let country = c["country"].as_str().and_then(Country::parse);
            let period = c["period"].as_str().and_then(Quarter::parse);
            if let (Some(country), Some(quarter)) = (country, period) {
                let vat_cents = c["delta_vat_cents"].as_i64().unwrap_or(0);
                out.push(Declared {
                    country,
                    quarter,
                    vat_cents,
                });
            }
        }
    }
    out
}

/// A deadline with the amount it asks for.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DeadlineRow {
    /// `ustva` | `oss` | `zm` | `annual_vat`.
    pub filing: String,
    pub period: String,
    pub due: String,
    /// The due day's start, unix seconds.
    pub due_at: i64,
    pub days_left: i64,
    pub moved: bool,
    pub note: String,
    /// What to pay (UStVA: Kz 83 without input VAT; OSS: Part 5); none for the ZM and the year.
    pub amount_cents: Option<Cents>,
    pub filed: bool,
}

/// The filing settings of `cfg` and the OSS registration.
pub fn filing_settings(cfg: &FinanceConfig, settings: &BTreeMap<String, String>) -> FilingSettings {
    FilingSettings {
        ustva_monthly: cfg.filing.ustva_monthly,
        extension: cfg.filing.extension,
        oss: oss_since(settings).is_some(),
        zm: cfg.filing.zm,
        company: true,
        founded: cfg.company.founded_day(),
    }
}

/// A deadline's filing as the documents and `tax_filings` name it.
fn filing_name(f: Filing) -> (&'static str, &'static str) {
    match f {
        Filing::Ustva => ("ustva", "ustva"),
        Filing::Oss => ("oss", "oss"),
        Filing::Zm => ("zm", "zm"),
        Filing::AnnualVat => ("annual_vat", "ust_annual"),
        Filing::CorporateTax => ("corporate_tax", "kst"),
        Filing::TradeTax => ("trade_tax", "gewst"),
        Filing::AnnualStatements => ("annual_statements", "statements"),
        Filing::Adoption => ("adoption", "adoption"),
        Filing::Deposit => ("deposit", "deposit"),
        Filing::Transparency => ("transparency", "transparency"),
    }
}

fn deadline_row(
    d: &Deadline,
    today: Day,
    entries: &[Entry],
    declared: &[Declared],
    filings: &[FiledRow],
) -> DeadlineRow {
    let (filing, kind) = filing_name(d.filing);
    let amount = match (d.filing, d.period) {
        (Filing::Ustva, p) => Some(returns::ustva(entries, p, 0, 0).kz83_cents),
        (Filing::Oss, Period::Quarter(q)) => {
            Some(returns::oss(entries, q, declared).total_vat_cents)
        }
        _ => None,
    };
    let period = d.period.to_string();
    let filed = filings
        .iter()
        .any(|f| f.return_kind == kind && f.period == period);
    DeadlineRow {
        filing: filing.to_string(),
        period,
        due: d.due.to_string(),
        due_at: d.due.unix(),
        days_left: d.due.0 - today.0,
        moved: d.moved,
        note: d.note.to_string(),
        amount_cents: amount,
        filed,
    }
}

/// The upcoming deadlines (PRICES.md §27) with their amounts and whether they were filed.
pub fn deadline_rows(
    today: Day,
    cfg: &FinanceConfig,
    settings: &BTreeMap<String, String>,
    entries: &[Entry],
    filings: &[FiledRow],
) -> Vec<DeadlineRow> {
    let declared = declared_from(filings);
    deadlines::upcoming(today, &filing_settings(cfg, settings))
        .iter()
        .map(|d| deadline_row(d, today, entries, &declared, filings))
        .collect()
}

/// The day the OSS registration took effect, from the settings.
pub fn oss_since(settings: &BTreeMap<String, String>) -> Option<Day> {
    settings.get("oss_since").and_then(|v| Day::parse(v))
}

/// A country's checkout policy: its `policy:<CC>` setting, else the launch default (PRICES.md
/// §8).
pub fn policy_of(settings: &BTreeMap<String, String>, country: Country) -> foreign::Policy {
    let key = format!("{}{country}", azlin_token::tax::POLICY_PREFIX);
    azlin_token::tax::policy_from(settings.get(&key).map(String::as_str), country)
}

// ---- finance summary -------------------------------------------------------------------------

/// `finance summary [--year Y]`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SummaryDoc {
    pub year: i64,
    pub from: String,
    pub to: String,
    pub oss_since: Option<String>,
    pub months: Vec<MonthSum>,
    pub countries: Vec<CountrySum>,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
    /// Sales whose evidence needs the advisor's look (PRICES.md §19).
    pub review: usize,
    pub conflicts: usize,
    /// The EUR 10,000 and EUR 100,000 thresholds.
    pub thresholds: Vec<ThresholdStatus>,
    /// Countries outside the EU we sold to in the last 12 months, against their thresholds.
    pub foreign: Vec<ForeignStatus>,
    /// The next deadlines.
    pub deadlines: Vec<DeadlineRow>,
    pub journal_entries: usize,
    pub notes: Vec<String>,
}

/// The summary of `year` (PRICES.md §33).
pub fn summary_doc(
    entries: &[Entry],
    year: i64,
    today: Day,
    cfg: &FinanceConfig,
    settings: &BTreeMap<String, String>,
    filings: &[FiledRow],
) -> SummaryDoc {
    let (from, to) = (Day::from_ymd(year, 1, 1), Day::from_ymd(year, 12, 31));
    let s = returns::summary(entries, from, to);
    let totals = returns::threshold_totals(entries, year);
    let since = oss_since(settings);
    let mut notes = vec![
        "Payer and drive are unlinkable (D37): the journal holds country codes, amounts, rates, \
         days and provider references, never a name, an email, an address or a drive."
            .to_string(),
        "azctl prepares the returns; you file them in Mein ELSTER and the BZSt portal and pay \
         (PRICES.md §28). Not legal or tax advice: PRICES.md §35.2 lists what the tax advisor \
         must confirm."
            .to_string(),
    ];
    if since.is_none() {
        notes.push(
            "No OSS registration recorded: EU consumers are taxed in Germany while the EUR \
             10,000 threshold holds (`finance settings --oss-since YYYY-MM-DD`, PRICES.md §18)."
                .to_string(),
        );
    }
    let deadlines: Vec<DeadlineRow> = deadline_rows(today, cfg, settings, entries, filings)
        .into_iter()
        .take(6)
        .collect();
    SummaryDoc {
        year,
        from: from.to_string(),
        to: to.to_string(),
        oss_since: since.map(|d| d.to_string()),
        months: s.months,
        countries: s.countries,
        gross_cents: s.gross_cents,
        net_cents: s.net_cents,
        vat_cents: s.vat_cents,
        sales: s.sales,
        reversals: s.reversals,
        review: s.review,
        conflicts: s.conflicts,
        thresholds: vec![
            threshold::eu_status(&totals),
            threshold::one_item_status(&totals),
        ],
        foreign: foreign_statuses(entries, today, settings),
        deadlines,
        journal_entries: entries.len(),
        notes,
    }
}

/// Every country outside the EU we sold to in the last 12 months, against its threshold and its
/// window (PRICES.md §24).
fn foreign_statuses(
    entries: &[Entry],
    today: Day,
    settings: &BTreeMap<String, String>,
) -> Vec<ForeignStatus> {
    let sold = returns::non_eu_sales(entries, today.plus(-364), today);
    sold.into_iter()
        .map(|(country, _)| {
            let rule = foreign::rule(country);
            let window = rule.map_or(foreign::Window::Rolling12Months, |r| r.window);
            let (from, to) = foreign::window_days(window, today);
            let sales = returns::non_eu_sales(entries, from, to)
                .into_iter()
                .find(|(c, _)| *c == country)
                .map_or(0, |(_, cents)| cents);
            let worldwide = returns::turnover(entries, from, to);
            foreign::status(country, sales, worldwide, policy_of(settings, country))
        })
        .collect()
}

// ---- finance ustva ---------------------------------------------------------------------------

/// A Kennzahl and its value.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct KzLine {
    pub kz: String,
    pub label: String,
    /// As the form wants it: whole euros for the taxable amounts, euros and cents for the tax.
    pub value: String,
    pub cents: Cents,
}

/// `finance ustva <period>`.
#[derive(Debug, Clone, Serialize)]
pub struct UstvaDoc {
    pub period: String,
    pub figures: Ustva,
    pub lines: Vec<KzLine>,
    pub due: String,
    pub moved: bool,
    pub filed: Option<FiledRow>,
    pub notes: Vec<String>,
    /// The dry run: what stops the return, what deserves a look (against the last period too).
    pub checks: Vec<azlin_tax::elster::Check>,
    /// Where `--xml` wrote ELSTER's XML.
    pub xml_path: Option<String>,
    /// Purchase invoices of the period whose record looks wrong.
    pub purchase_findings: Vec<String>,
    /// The rates the sales in other currencies were converted with, once each (the notes say
    /// the same in words); what lets a reader recompute the figures from the journal.
    pub rates: Vec<azlin_tax::fx::UsedRate>,
    /// The entries (by `seq`) declared at their provider's euros: no rate is published for
    /// their currency.
    pub by_settlement: Vec<i64>,
}

/// The UStVA of `period` (PRICES.md §27) with only Kz 66 given for the purchase side.
#[cfg(test)]
pub fn ustva_doc(
    entries: &[Entry],
    period: Period,
    input_vat: Cents,
    special_prepayment: Cents,
    cfg: &FinanceConfig,
    filed: Option<FiledRow>,
) -> UstvaDoc {
    let purchases = azlin_tax::purchases::PurchaseVat {
        kz66_cents: input_vat,
        ..Default::default()
    };
    ustva_doc_with(entries, period, &purchases, special_prepayment, cfg, filed)
}

/// The UStVA of `period` with the purchase side of the books' invoices.
pub fn ustva_doc_with(
    entries: &[Entry],
    period: Period,
    purchases: &azlin_tax::purchases::PurchaseVat,
    special_prepayment: Cents,
    cfg: &FinanceConfig,
    filed: Option<FiledRow>,
) -> UstvaDoc {
    let figures = returns::ustva_with(entries, period, purchases, special_prepayment);
    let (due, moved) = deadlines::ustva_due(period, cfg.filing.extension);
    let year = period.first_day().year();
    let mut notes = vec![
        format!(
            "Mein ELSTER, Umsatzsteuer-Voranmeldung {year}, period {period}: upload the XML of \
             `--xml` or type the values below; the ERiC path sends it directly once enabled."
        ),
        "The purchase side (Kz 46/47, 84/85, 89/61, 66, 67) comes from the purchase invoices \
         of the books (`finance invoice add`); --input-vat overrides Kz 66. Kz 39 only in the \
         year's last return with the extension."
            .to_string(),
        format!("Pay Kz 83 to the Finanzamt by {due}."),
    ];
    if !figures.other_rates.is_empty() {
        let other = "German sales at another rate than 19 %: enter them with the advisor.";
        notes.push(other.to_string());
    }
    UstvaDoc {
        period: period.to_string(),
        lines: ustva_lines(&figures),
        figures,
        due: due.to_string(),
        moved,
        filed,
        checks: Vec::new(),
        xml_path: None,
        purchase_findings: Vec::new(),
        rates: Vec::new(),
        by_settlement: Vec::new(),
        notes,
    }
}

/// The form's lines.
fn ustva_lines(u: &Ustva) -> Vec<KzLine> {
    let line = |kz: &str, label: &str, value: String, cents: Cents| KzLine {
        kz: kz.to_string(),
        label: label.to_string(),
        value,
        cents,
    };
    let whole = |kz: &str, label: &str, e: i64| line(kz, label, e.to_string(), e * 100);
    let cents = |kz: &str, label: &str, c: Cents| line(kz, label, money::euros(c), c);
    let mut lines = vec![
        whole("81", KZ81, u.kz81_euros),
        cents("81 tax", KZ81_TAX, u.kz81_tax_cents),
        whole("45", KZ45, u.kz45_euros),
        whole("21", KZ21, u.kz21_euros),
        cents("66", KZ66, u.kz66_cents),
        cents("39", KZ39, u.kz39_cents),
        cents("83", KZ83, u.kz83_cents),
    ];
    // the purchase side, when the period has any, before Kz 66
    let purchases = [
        whole("46", KZ46, u.kz46_euros),
        cents("47", KZ47, u.kz47_cents),
        whole("84", KZ84, u.kz84_euros),
        cents("85", KZ85, u.kz85_cents),
        whole("89", KZ89, u.kz89_euros),
        cents("89 tax", KZ89_TAX, u.kz89_tax_cents),
        cents("61", KZ61, u.kz61_cents),
        cents("67", KZ67, u.kz67_cents),
    ];
    let at = lines.len().saturating_sub(3);
    let extra: Vec<KzLine> = purchases.into_iter().filter(|l| l.cents != 0).collect();
    lines.splice(at..at, extra);
    lines
}

const KZ46: &str =
    "Sonstige Leistungen eines im übrigen Gemeinschaftsgebiet ansässigen Unternehmers (§ 13b Abs. 1 UStG), volle EUR";
const KZ47: &str = "Steuer darauf";
const KZ84: &str = "Andere Leistungen (§ 13b Abs. 2 Nr. 1, 2, 4 bis 12 UStG), volle EUR";
const KZ85: &str = "Steuer darauf";
const KZ89: &str = "Innergemeinschaftliche Erwerbe zu 19 %, volle EUR";
const KZ89_TAX: &str = "Steuer darauf";
const KZ61: &str = "Vorsteuer aus innergemeinschaftlichem Erwerb";
const KZ67: &str = "Vorsteuer aus Leistungen im Sinne des § 13b UStG";

const KZ81: &str = "Steuerpflichtige Umsätze zu 19 % (Bemessungsgrundlage, volle EUR)";
const KZ81_TAX: &str = "Steuer darauf";
const KZ45: &str = "Übrige nicht steuerbare Umsätze (Leistungsort nicht im Inland)";
const KZ21: &str = "Nicht steuerbare sonstige Leistungen (§ 18b Satz 1 Nr. 2 UStG)";
const KZ66: &str = "Vorsteuerbeträge";
const KZ39: &str = "Anrechnung der Sondervorauszahlung";
const KZ83: &str = "Verbleibende Umsatzsteuer-Vorauszahlung (negativ: Erstattung)";

// ---- finance oss -----------------------------------------------------------------------------

// ---- sales in other currencies in the returns ------------------------------------------------

/// The ECB's reference rates of the last 90 days.
pub const ECB_HIST_90D: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml";
/// The ECB's reference rates since 1999.
pub const ECB_HIST: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist.xml";
/// The 90-day file is a few hundred kilobytes, the whole history some megabytes.
const ECB_HIST_90D_MAX: usize = 2 * 1024 * 1024;
const ECB_HIST_MAX: usize = 64 * 1024 * 1024;

/// The ECB file that has the rates from `oldest` on: the 90-day file while that is recent.
#[must_use]
pub fn ecb_file_for(oldest: Day, today: Day) -> &'static str {
    if today.0 - oldest.0 <= 80 {
        ECB_HIST_90D
    } else {
        ECB_HIST
    }
}

#[cfg(test)]
thread_local! {
    /// What a test serves instead of the ECB's rates file: the file, or the failure (the commands
    /// that declare a sale in another currency are tested through their own entry points,
    /// REVIEW28-delta MONEY-APPS-16).
    pub(crate) static ECB_FILE: std::cell::RefCell<Option<Result<String, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// The ECB's rates file at `url`, at most `max` bytes: fetched now, or in a test what it set.
async fn ecb_file(url: &str, max: usize) -> Result<String, String> {
    #[cfg(test)]
    if let Some(served) = ECB_FILE.with(|f| f.borrow().clone()) {
        return served;
    }
    super::abroad::ecb_text(url, max).await
}

/// `entries` as the returns declare them: a sale in another currency at the rate § 16 (6) UStG
/// names (azlin_tax::fx::vat_view), the ECB's rates fetched only when there is one.
pub async fn vat_view_for(entries: &[Entry], today: Day) -> anyhow::Result<azlin_tax::fx::VatView> {
    let needed: Vec<Day> = entries
        .iter()
        .filter(|e| e.charged.is_some())
        .map(|e| match e.scheme {
            azlin_tax::journal::Scheme::Oss => e.corrects_period.unwrap_or(e.quarter).last_day(),
            _ => e.month.first_day(),
        })
        .collect();
    let Some(oldest) = needed.iter().min().copied() else {
        return Ok(azlin_tax::fx::VatView {
            entries: entries.to_vec(),
            ..Default::default()
        });
    };
    let url = ecb_file_for(oldest, today);
    let max = if url == ECB_HIST_90D {
        ECB_HIST_90D_MAX
    } else {
        ECB_HIST_MAX
    };
    let text = ecb_file(url, max)
        .await
        .map_err(|e| out::err(out::FAILED, e))?;
    let days = azul_pay_methods::currency::parse_ecb(&text)
        .map_err(|e| out::err(out::FAILED, format!("ECB: {e}")))?;
    let ecb = azlin_tax::fx::EcbDays::from_parsed(&days).map_err(|e| out::err(out::FAILED, e))?;
    Ok(azlin_tax::fx::vat_view(entries, &ecb))
}

/// What a return says about its sales in other currencies: every rate used, the entries declared
/// at their provider's euros, the rates missing.
#[must_use]
pub fn fx_notes(view: &azlin_tax::fx::VatView) -> Vec<String> {
    let mut out = Vec::new();
    for r in &view.rates {
        let micro = r.per_eur_micro;
        let rate = format!("{}.{:06}", micro / 1_000_000, micro % 1_000_000);
        let rule = match r.rule {
            "ecb_period_end" => "the ECB's rate of the tax period's last day or the next publication (§ 16 (6) S. 4/5 UStG)",
            _ => "the BMF's monthly average, the mean of the ECB's rates of the month (§ 16 (6) S. 1 UStG)",
        };
        out.push(format!(
            "{} at {rate} per euro on {}: {rule}",
            r.currency, r.at
        ));
    }
    if !view.by_settlement.is_empty() {
        let seqs: Vec<String> = view.by_settlement.iter().map(i64::to_string).collect();
        out.push(format!(
            "entry {} is in a currency neither the ECB nor the BMF quotes: declared at the euros its provider settled, the day rate by bank notice of § 16 (6) S. 3 UStG, which the tax office must allow",
            seqs.join(", entry ")
        ));
    }
    for m in &view.missing {
        out.push(format!("missing rate: {m}"));
    }
    out
}

/// The UStVA `doc` with what `view` converted: its notes and the rates and entries behind them.
#[must_use]
pub fn ustva_with_fx(mut doc: UstvaDoc, view: &azlin_tax::fx::VatView) -> UstvaDoc {
    doc.notes.extend(fx_notes(view));
    doc.rates.clone_from(&view.rates);
    doc.by_settlement.clone_from(&view.by_settlement);
    doc
}

/// `doc` with its notes on other currencies; a missing rate writes no CSV.
#[must_use]
pub fn with_fx(mut doc: OssDoc, view: &azlin_tax::fx::VatView) -> OssDoc {
    doc.notes.extend(fx_notes(view));
    if !view.missing.is_empty() {
        doc.csv = None;
        doc.csv_error = Some(format!(
            "no exchange rate for a sale in another currency: {}",
            view.missing.join("; ")
        ));
    }
    doc
}

/// `finance oss <quarter> [--csv FILE]`.
#[derive(Debug, Clone, Serialize)]
pub struct OssDoc {
    pub quarter: String,
    #[serde(rename = "return")]
    pub ret: OssReturn,
    /// The BZSt portal's import file, when it can be written.
    pub csv: Option<String>,
    /// Why it can't.
    pub csv_error: Option<String>,
    /// Where `--csv` wrote it.
    pub csv_path: Option<String>,
    pub due: String,
    pub filed: Option<FiledRow>,
    pub notes: Vec<String>,
}

/// The OSS return of `quarter` (PRICES.md §27).
pub fn oss_doc(
    entries: &[Entry],
    quarter: Quarter,
    declared: &[Declared],
    filed: Option<FiledRow>,
) -> OssDoc {
    let ret = returns::oss(entries, quarter, declared);
    let (csv, csv_error) = match returns::oss_csv(&ret) {
        Ok(csv) => (Some(csv), None),
        Err(why) => (None, Some(why)),
    };
    let due = deadlines::oss_due(quarter);
    let total = money::euros(ret.total_vat_cents);
    let mut notes = vec![
        format!(
            "BZSt online portal (BOP), One-Stop-Shop EU, Steuererklärung {quarter}: import the CSV \
             (--csv FILE), check it against the lines here, submit."
        ),
        format!(
            "Transfer EUR {total} to the Bundeskasse with the return's reference number and the \
             period so that it arrives by {due}: this deadline does not move off weekends \
             (PRICES.md §27). Then record it: finance filed oss {quarter} --reference ..."
        ),
    ];
    if ret.nil {
        let nil = "Nothing sold and nothing corrected: the nil return is still due.";
        notes.push(nil.to_string());
    }
    OssDoc {
        quarter: quarter.to_string(),
        ret,
        csv,
        csv_error,
        csv_path: None,
        due: due.to_string(),
        filed,
        notes,
    }
}

// ---- finance journal -------------------------------------------------------------------------

/// `finance journal [--from D] [--to D] [--verify]`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct JournalDoc {
    pub from: Option<String>,
    pub to: Option<String>,
    pub entries: Vec<EntryRow>,
    /// Every entry in the journal.
    pub total: usize,
    /// The whole chain verifies (PRICES.md §29) and every anchor of a filing holds ([`anchor_problems`]).
    pub verified: bool,
    pub chain_error: Option<ChainError>,
    pub error: Option<String>,
    /// The filings that carry an anchor (REVIEW28 T2-15): the audit key's signature over the
    /// filing and the journal's head it covers.
    #[serde(default)]
    pub anchored: usize,
    /// What the anchors find that the chain alone cannot: a cut tail, a rewrite with recomputed
    /// hashes, a filing edited after it was signed, a key nobody registered.
    #[serde(default)]
    pub anchor_problems: Vec<String>,
}

/// The entries between `from` and `to`, and the check of the whole chain `all`.
pub fn journal_doc(all: &[Entry], from: Option<Day>, to: Option<Day>) -> JournalDoc {
    let verdict = journal::verify(all);
    let inside = |e: &&Entry| from.is_none_or(|f| e.day >= f) && to.is_none_or(|t| e.day <= t);
    JournalDoc {
        from: from.map(|d| d.to_string()),
        to: to.map(|d| d.to_string()),
        entries: all.iter().filter(inside).map(entry_row).collect(),
        total: all.len(),
        verified: verdict.is_ok(),
        chain_error: verdict.clone().err(),
        error: verdict.err().map(|e| e.to_string()),
        anchored: 0,
        anchor_problems: Vec::new(),
    }
}

// ---- the anchor of a filing (REVIEW28 T2-15) --------------------------------------------------
//
// The journal is a hash chain, and a chain proves only that its rows follow each other: a tail cut
// off verifies, and so does a rewrite with the hashes computed again. Each filing therefore carries
// an anchor: the operator's audit key's signature over the filing (kind, period, the hash of the
// figures, the journal entry it covers, the day) and over the hash of that entry and of the books'
// newest record, made when the return is recorded. `finance journal` checks them: a filing edited
// after it was signed, an entry the filing covers that is gone or is another entry, and a key the
// operators did not register are findings. The chain after the newest anchor is still only a chain;
// the next filing anchors it.

/// What the audit key signs for a filing: the kind, the period, the SHA-256 of the figures as
/// stored, the journal entry the filing covers and that entry's hash, the day it was recorded and
/// the newest record of the books journal (`seq`, `hash`); as one JSON array, hashed (hex), so no
/// field runs into the next.
#[must_use]
pub fn filing_digest(
    kind: &str,
    period: &str,
    figures: &str,
    seq_to: i64,
    filed_day: i64,
    head: Option<&str>,
    books: Option<(i64, &str)>,
) -> String {
    let body = json!([
        "azlin-filing-anchor-v1",
        kind,
        period,
        azlin_proto::hex(&azlin_proto::sha256(figures.as_bytes())),
        seq_to,
        head,
        filed_day,
        books.map(|(seq, hash)| json!([seq, hash])),
    ]);
    azlin_proto::hex(&azlin_proto::sha256(body.to_string().as_bytes()))
}

/// The anchor of a filing as it is stored: the key's id, the hashes it saw, its signature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub v: u8,
    /// The audit key's id (`operator_keys.key_id`).
    pub key: String,
    /// The hash of the journal entry `journal_seq_to` names; none for a filing that covers no entry.
    pub head: Option<String>,
    /// The newest record of the books journal when the filing was recorded: `[seq, hash]`.
    pub books: Option<(i64, String)>,
    pub sig: String,
}

/// A filing row as the anchor check reads it: the stored text of the figures, not their parse.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchoredFiling {
    pub id: i64,
    pub kind: String,
    pub period: String,
    pub figures: String,
    pub seq_to: i64,
    pub filed_day: i64,
    pub anchor: String,
}

/// The anchor of a filing about to be recorded, signed by `key`.
fn anchor_for(
    key: &super::audit::AuditKey,
    r: &FilingRow,
    figures: &str,
    head: Option<String>,
    books: Option<(i64, String)>,
) -> String {
    let digest = filing_digest(
        &r.kind,
        &r.period,
        figures,
        r.journal_seq_to,
        r.filed_day.0,
        head.as_deref(),
        books.as_ref().map(|(seq, hash)| (*seq, hash.as_str())),
    );
    let anchor = Anchor {
        v: 1,
        key: key.id.clone(),
        head,
        books,
        sig: key.sign(&digest),
    };
    json!(anchor).to_string()
}

/// What is wrong with the anchored `filings`, judged against the journal `entries`, the books
/// journal's hash at each seq an anchor names (`books`) and the audit keys the operators
/// registered (`keys`: id -> public half, base64). Empty: every anchor holds.
#[must_use]
pub fn anchor_problems(
    filings: &[AnchoredFiling],
    entries: &[Entry],
    books: &BTreeMap<i64, String>,
    keys: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for f in filings {
        let what = format!("filing #{} ({} {})", f.id, f.kind, f.period);
        let Ok(a) = serde_json::from_str::<Anchor>(&f.anchor) else {
            out.push(format!("{what}: its anchor does not read"));
            continue;
        };
        let Some(pubkey) = keys.get(&a.key) else {
            out.push(format!(
                "{what}: signed by audit key {}, which no operator registered",
                a.key
            ));
            continue;
        };
        let digest = filing_digest(
            &f.kind,
            &f.period,
            &f.figures,
            f.seq_to,
            f.filed_day,
            a.head.as_deref(),
            a.books.as_ref().map(|(seq, hash)| (*seq, hash.as_str())),
        );
        if azlin_proto::keys::ed::verify_b64(pubkey, digest.as_bytes(), &a.sig).is_err() {
            out.push(format!(
                "{what}: its anchor's signature does not verify: the row was changed after it was signed"
            ));
            continue;
        }
        if let Some(head) = &a.head {
            match entries.iter().find(|e| e.seq == f.seq_to) {
                None => out.push(format!(
                    "{what}: the journal has no entry #{}, which the filing covers (a cut tail)",
                    f.seq_to
                )),
                Some(e) if &e.hash != head => out.push(format!(
                    "{what}: journal entry #{} is not the entry the filing saw (its hash is {}, the anchor says {head}): the journal was rewritten",
                    f.seq_to, e.hash
                )),
                Some(_) => {}
            }
        }
        if let Some((seq, hash)) = &a.books {
            match books.get(seq) {
                None => out.push(format!(
                    "{what}: the books journal has no record #{seq}, which the filing saw (a cut tail)"
                )),
                Some(have) if have != hash => out.push(format!(
                    "{what}: books record #{seq} is not the record the filing saw: the books were rewritten"
                )),
                Some(_) => {}
            }
        }
    }
    out
}

/// The anchored filings (`tax_filings.anchor` not null), oldest first. A database without the table
/// or the column refuses ([`gap`]): the check of the anchors that read "no anchored filing" from it
/// said "0 anchors checked" and found nothing, which is no proof the journal was never rewritten.
async fn load_anchored(ctl: &Ctl) -> anyhow::Result<Vec<AnchoredFiling>> {
    let sql = "select id, return_kind, period, figures, journal_seq_to, filed_day, anchor from tax_filings where anchor is not null order by id";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| gap(e, "the tax filings' anchor column is missing"))?;
    Ok(rows
        .iter()
        .map(|r| AnchoredFiling {
            id: r.i64("id"),
            kind: r.str("return_kind"),
            period: r.str("period"),
            figures: r.str("figures"),
            seq_to: r.i64("journal_seq_to"),
            filed_day: r.i64("filed_day"),
            anchor: r.str("anchor"),
        })
        .collect())
}

/// The hash of the journal entry `seq` (none for a filing that covers no entry, `seq` 0). An entry
/// the journal does not have is an error: a filing is not recorded against a journal that lacks the
/// entry it says it covers.
async fn journal_hash_at(ctl: &Ctl, seq: i64) -> anyhow::Result<Option<String>> {
    if seq <= 0 {
        return Ok(None);
    }
    match ctl
        .client
        .query("select hash from tax_journal where seq = ?", args![seq])
        .await
    {
        Ok(rows) => match rows.first() {
            Some(r) => Ok(Some(r.str("hash"))),
            None => Err(out::err(
                out::REFUSED,
                format!("the tax journal has no entry #{seq}, which this filing covers"),
            )),
        },
        Err(e) => Err(gap(e, "the tax journal is missing")),
    }
}

/// The books journal's newest record: `(seq, hash)`; none while there is no record. A database
/// without the table refuses ([`gap`]): a filing anchored without the books' head would claim the
/// books held nothing.
async fn books_head(ctl: &Ctl) -> anyhow::Result<Option<(i64, String)>> {
    let sql = "select seq, hash from books_journal order by seq desc limit 1";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| gap(e, "the books journal is missing"))?;
    Ok(rows.first().map(|r| (r.i64("seq"), r.str("hash"))))
}

/// The audit keys the operators registered: id -> public half. A database without the table
/// refuses ([`gap`]): with no keys every anchor would read as signed by a stranger.
async fn audit_keys(ctl: &Ctl) -> anyhow::Result<BTreeMap<String, String>> {
    let rows = ctl
        .client
        .query("select key_id, pubkey from operator_keys", vec![])
        .await
        .map_err(|e| gap(e, "the operator keys table is missing"))?;
    Ok(rows
        .iter()
        .map(|r| (r.str("key_id"), r.str("pubkey")))
        .collect())
}

/// The anchors of the filings checked: how many, and what they find.
async fn check_anchors(ctl: &Ctl, entries: &[Entry]) -> anyhow::Result<(usize, Vec<String>)> {
    let filings = load_anchored(ctl).await?;
    if filings.is_empty() {
        return Ok((0, Vec::new()));
    }
    let keys = audit_keys(ctl).await?;
    // the books records the anchors name, by seq
    let mut books = BTreeMap::new();
    for f in &filings {
        let Ok(a) = serde_json::from_str::<Anchor>(&f.anchor) else {
            continue;
        };
        if let Some((seq, _)) = a.books {
            if let std::collections::btree_map::Entry::Vacant(slot) = books.entry(seq) {
                let rows = ctl
                    .client
                    .query("select hash from books_journal where seq = ?", args![seq])
                    .await;
                // a table the database lacks is no "the books have no such record": it refuses
                let rows = rows.map_err(|e| gap(e, "the books journal is missing"))?;
                if let Some(r) = rows.first() {
                    slot.insert(r.str("hash"));
                }
            }
        }
    }
    Ok((
        filings.len(),
        anchor_problems(&filings, entries, &books, &keys),
    ))
}

// ---- finance evidence ------------------------------------------------------------------------

/// `finance evidence [--days 90]`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct EvidenceDoc {
    pub days: i64,
    pub from: String,
    pub sales: usize,
    /// Sales whose resolution needs the advisor's look: the declared fallback, one weak item, none.
    pub review: Vec<EntryRow>,
    /// Sales where an item named another country.
    pub conflicts: Vec<EntryRow>,
    /// Sales booked in a country we block (a manipulated checkout; refund by hand, PRICES.md §24).
    pub blocked: Vec<EntryRow>,
    /// Sales per resolution rule.
    pub rules: BTreeMap<String, usize>,
    pub notes: Vec<String>,
}

/// The evidence of the sales of the last `days` days (PRICES.md §19, §23).
pub fn evidence_doc(
    entries: &[Entry],
    today: Day,
    days: azlin_proto::units::Days,
    settings: &BTreeMap<String, String>,
) -> EvidenceDoc {
    let from = today.plus(-i64::from(days.get()));
    let sales: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.kind != Kind::Reversal && within(e, from, today))
        .collect();
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    for e in &sales {
        *rules.entry(e.rule.as_str().to_string()).or_default() += 1;
    }
    let pick = |keep: &dyn Fn(&Entry) -> bool| -> Vec<EntryRow> {
        sales
            .iter()
            .filter(|e| keep(e))
            .map(|e| entry_row(e))
            .collect()
    };
    let blocked = |e: &Entry| {
        e.scheme == Scheme::NonEu && policy_of(settings, e.country) == foreign::Policy::Block
    };
    EvidenceDoc {
        days: i64::from(days.get()),
        from: from.to_string(),
        sales: sales.len(),
        review: pick(&|e| e.rule.needs_review()),
        conflicts: pick(&|e| e.conflict),
        blocked: pick(&blocked),
        rules,
        notes: vec![
            "Two of three country codes decide; under our uniform prices the declared country is \
             the fallback when all differ (PRICES.md §19). Review these with the tax advisor \
             periodically (§16 item 4)."
                .to_string(),
            "A sale in a blocked country means a manipulated checkout: refund it at the provider \
             (PRICES.md §24)."
                .to_string(),
        ],
    }
}

// ---- finance rates ---------------------------------------------------------------------------

/// A member state's rate in the table.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RateLine {
    pub country: String,
    pub rate_permille: u32,
    /// The first day of this rate.
    pub since: String,
    pub source: String,
}

/// A prepaid sale whose period straddles a rate change of its country (PRICES.md §22).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StraddleRow {
    pub seq: i64,
    pub checkout_id: String,
    pub country: String,
    pub paid_day: String,
    pub months: i64,
    pub ends_day: String,
    pub change_day: String,
    pub from_permille: u32,
    pub to_permille: u32,
    /// The VAT the new rate adds on the part of the period after the change, at the fixed gross.
    pub extra_vat_cents: Cents,
}

/// The table against TEDB.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RatesCheck {
    pub day: String,
    pub differences: Vec<Difference>,
    pub error: Option<String>,
    pub ok: bool,
}

/// `finance rates [--check]`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RatesDoc {
    pub day: String,
    pub table: Vec<RateLine>,
    pub changes_after: Vec<RateChange>,
    pub straddling: Vec<StraddleRow>,
    pub check: Option<RatesCheck>,
}

/// `e` was booked between `from` and `to`.
fn within(e: &Entry, from: Day, to: Day) -> bool {
    from <= e.day && e.day <= to
}

/// The months of a receipt line (`Azlin Storage 1TB, 12 months` is 12).
pub fn months_of(service: &str) -> i64 {
    let words: Vec<&str> = service.split_whitespace().collect();
    words
        .windows(2)
        .find(|w| w[1].starts_with("month"))
        .and_then(|w| w[0].parse().ok())
        .unwrap_or(0)
}

/// The rate changes the service period of `e` straddles, at its own country's rate (an OSS sale,
/// or a German one), with the VAT the new rate adds on the part after the change.
fn straddles(e: &Entry) -> Vec<StraddleRow> {
    let german = e.scheme == Scheme::Domestic && e.country == Country::DE;
    let own_rate = e.scheme == Scheme::Oss || german;
    let months = months_of(&e.service);
    if e.kind == Kind::Reversal || !own_rate || months < 1 {
        return Vec::new();
    }
    let ends = e
        .day
        .plus(money::div_round(i128::from(months) * 365, 12) as i64);
    let total = i128::from((ends.0 - e.day.0).max(1));
    rates::changes_within(e.country, e.day, ends)
        .into_iter()
        .filter(|ch| ch.from_permille == e.rate_permille)
        .map(|ch| {
            let more = money::vat_in_gross(e.gross, ch.to_permille)
                - money::vat_in_gross(e.gross, ch.from_permille);
            let after = i128::from(ends.0 - ch.day.0);
            StraddleRow {
                seq: e.seq,
                checkout_id: e.checkout_id.clone(),
                country: e.country.to_string(),
                paid_day: e.day.to_string(),
                months,
                ends_day: ends.to_string(),
                change_day: ch.day.to_string(),
                from_permille: ch.from_permille,
                to_permille: ch.to_permille,
                extra_vat_cents: money::div_round(i128::from(more) * after, total) as Cents,
            }
        })
        .collect()
}

/// The rates on `today`, the changes to come, the booked sales straddling a change, and the
/// TEDB check's outcome (`Ok`: TEDB's standard rates; `Err`: why it could not be asked).
pub fn rates_doc(
    entries: &[Entry],
    today: Day,
    check: Option<Result<Vec<(Country, u32)>, String>>,
) -> RatesDoc {
    let rows = rates::rows();
    let table = rates::table_on(today)
        .into_iter()
        .map(|(country, rate)| {
            let row = rows
                .iter()
                .rev()
                .find(|r| r.country == country && r.from <= today);
            RateLine {
                country: country.to_string(),
                rate_permille: rate,
                since: row.map(|r| r.from.to_string()).unwrap_or_default(),
                source: row.map(|r| r.source.to_string()).unwrap_or_default(),
            }
        })
        .collect();
    let check = check.map(|answer| match answer {
        Ok(tedb) => {
            let differences = azlin_tax::tedb::compare(today, &tedb);
            RatesCheck {
                day: today.to_string(),
                ok: differences.is_empty(),
                differences,
                error: None,
            }
        }
        Err(why) => RatesCheck {
            day: today.to_string(),
            differences: Vec::new(),
            error: Some(why),
            ok: false,
        },
    });
    RatesDoc {
        day: today.to_string(),
        table,
        changes_after: rates::changes_after(today),
        straddling: entries.iter().flat_map(straddles).collect(),
        check,
    }
}

// ---- finance deadlines -----------------------------------------------------------------------

/// `finance deadlines`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DeadlinesDoc {
    pub today: String,
    pub deadlines: Vec<DeadlineRow>,
    pub notes: Vec<String>,
}

// ---- finance costs ---------------------------------------------------------------------------

/// One monthly cost and where it comes from.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CostLine {
    pub name: String,
    /// The server provider's name, or `finance.toml`.
    pub source: String,
    pub monthly_cents: Cents,
    pub note: Option<String>,
}

/// `finance costs`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CostsDoc {
    pub items: Vec<CostLine>,
    pub monthly_cents: Cents,
    pub per_tb_month_cents: Cents,
    pub compliance_yearly_cents: Cents,
    /// Why a server provider's costs could not be read (none: they were, or none was asked).
    pub provider_error: Option<String>,
    pub config_path: String,
    /// The month's actual costs from the books (invoices, write-offs), per stored TB and per
    /// paying customer.
    pub month: Option<super::bookkeeping::MonthCosts>,
    /// The month's purchase side of the UStVA.
    pub purchase_vat: Option<azlin_tax::purchases::PurchaseVat>,
    /// `--model`: the cost model and its break-even and runway.
    pub model: Option<super::bookkeeping::ModelDoc>,
    /// Records the books could not read.
    pub findings: Vec<String>,
}

/// `104.00` as cents.
fn euros_to_cents(s: &str) -> Option<Cents> {
    // plain decimal euros (`123.45`, `7`, `0.5`): digits, and at most two after a point. No sign,
    // exponent, `inf`/`NaN`, separator or third decimal: an amount for a return is taken as typed
    // or refused, never rounded through a float (ARCH27 K8-11: `inf` filed i64::MAX, `1e3` 1000)
    let s = s.trim();
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 13 || !digits(whole) {
        return None;
    }
    if s.contains('.') && (frac.is_empty() || frac.len() > 2 || !digits(frac)) {
        return None;
    }
    let cents: Cents = match frac.len() {
        0 => 0,
        1 => frac.parse::<Cents>().ok()? * 10,
        _ => frac.parse().ok()?,
    };
    whole
        .parse::<Cents>()
        .ok()?
        .checked_mul(100)?
        .checked_add(cents)
}

/// The costs of `cfg` and the providers' servers (`Err`: why a provider's API could not be asked).
pub fn costs_doc(cfg: &FinanceConfig, servers: Result<Vec<CostLine>, String>) -> CostsDoc {
    let mut items: Vec<CostLine> = Vec::new();
    let provider_error = match servers {
        Ok(lines) => {
            items.extend(lines);
            None
        }
        Err(why) => Some(why),
    };
    for i in &cfg.costs.items {
        items.push(CostLine {
            name: i.name.clone(),
            source: "finance.toml".into(),
            monthly_cents: i.monthly_cents,
            note: None,
        });
    }
    CostsDoc {
        monthly_cents: items.iter().map(|i| i.monthly_cents).sum(),
        items,
        per_tb_month_cents: cfg.costs.per_tb_month_cents,
        compliance_yearly_cents: cfg.costs.compliance_yearly_cents,
        provider_error,
        config_path: config_path().display().to_string(),
        ..CostsDoc::default()
    }
}

// ---- finance project -------------------------------------------------------------------------

/// What `finance project` overrides of the configured assumptions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectOverrides {
    pub months: Option<u32>,
    pub start_subscribers: Option<f64>,
    pub new_per_month: Option<f64>,
    pub growth: Option<f64>,
    pub churn: Option<f64>,
    pub yearly_share: Option<f64>,
    pub fill: Option<f64>,
    pub vat_permille: Option<u32>,
}

/// The price a monthly cost of doing it ourselves pays off at, per tier and route.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BreakEven {
    pub tier: String,
    /// `month` | `year`.
    pub period: String,
    pub price_cents: Cents,
    pub mor: String,
    /// The gross revenue a month above which doing the VAT ourselves is cheaper; none when the
    /// merchant of record is not dearer per payment.
    pub monthly_cents: Option<Cents>,
}

/// `finance project`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectDoc {
    pub assumptions: Assumptions,
    pub costs: Costs,
    pub projection: Projection,
    pub break_even: Vec<BreakEven>,
    pub notes: Vec<String>,
}

/// The country mix's VAT over the last 12 months of sales (net-weighted, per mille).
pub fn journal_vat(entries: &[Entry], today: Day) -> Option<u32> {
    let from = today.plus(-364);
    let rc = Scheme::ReverseCharge;
    let (net, vat) = entries
        .iter()
        .filter(|e| within(e, from, today) && e.scheme != rc)
        .fold((0, 0), |(n, v), e| (n + e.net, v + e.vat));
    if net <= 0 {
        return None;
    }
    let permille = money::div_round(1000 * i128::from(vat), i128::from(net));
    Some(permille as u32)
}

/// The projection of `cfg.project` with `o` applied, priced by `ladder` (the active signed one),
/// against `monthly_costs` (servers and items) and the configured compliance and per-TB costs
/// (PRICES.md §32, §30).
pub fn project_doc(
    cfg: &FinanceConfig,
    o: &ProjectOverrides,
    ladder: &azlin_proto::prices::Ladder,
    monthly_costs: Cents,
    journal_vat: Option<u32>,
) -> ProjectDoc {
    let p = &cfg.project;
    let tiers: Vec<TierPlan> = ladder
        .tiers
        .iter()
        .filter_map(|t| {
            let price = t.price(&ladder.currency)?;
            Some(TierPlan {
                id: t.id.clone(),
                // a tier sold only yearly is a twelfth of its year a month
                month_cents: if t.yearly_only {
                    price.year_cents / 12
                } else {
                    price.month_cents
                },
                year_cents: price.year_cents,
                quota_tb: t.quota_bytes as f64 / 1e12,
                share: p.mix.get(&t.id).copied().unwrap_or(0.0),
            })
        })
        .collect();
    let route = |name: &str, fallback: Route| Route::parse(name).unwrap_or(fallback);
    let vat_permille = o
        .vat_permille
        .or(p.vat_permille)
        .or(journal_vat)
        .unwrap_or(200);
    let assumptions = Assumptions {
        months: o.months.unwrap_or(p.months),
        start_subscribers: o.start_subscribers.unwrap_or(p.start_subscribers),
        new_per_month: o.new_per_month.unwrap_or(p.new_per_month),
        growth: o.growth.unwrap_or(p.growth),
        churn: o.churn.unwrap_or(p.churn),
        yearly_share: o.yearly_share.unwrap_or(p.yearly_share),
        vat_permille,
        fill: o.fill.unwrap_or(p.fill),
        tiers,
        route_monthly: route(&p.route_monthly, Route::GocardlessSepa),
        route_yearly: route(&p.route_yearly, Route::StripeCard),
    };
    let costs = Costs {
        fixed_monthly_cents: monthly_costs,
        per_tb_month_cents: cfg.costs.per_tb_month_cents,
        compliance_yearly_cents: cfg.costs.compliance_yearly_cents,
    };
    let mut break_even = Vec::new();
    for t in &assumptions.tiers {
        let periods = [
            ("month", t.month_cents, assumptions.route_monthly),
            ("year", t.year_cents, assumptions.route_yearly),
        ];
        for (period, price, ours) in periods {
            for mor in Route::MOR {
                let yearly = costs.compliance_yearly_cents;
                break_even.push(BreakEven {
                    tier: t.id.clone(),
                    period: period.to_string(),
                    price_cents: price,
                    mor: mor.as_str().to_string(),
                    monthly_cents: fees::break_even_monthly(price, ours, mor, yearly),
                });
            }
        }
    }
    let notes = vec![
        "A model for decisions, not a forecast: every number comes from the assumptions."
            .to_string(),
        format!(
            "Costs: EUR {} a month fixed (finance costs), EUR {} per stored TB a month beyond it, \
             EUR {} a year for doing the VAT ourselves.",
            money::euros(costs.fixed_monthly_cents),
            money::euros(costs.per_tb_month_cents),
            money::euros(costs.compliance_yearly_cents)
        ),
        "The merchant-of-record rows sell the same months through Stripe Managed Payments, \
         Paddle, Polar or Creem: their fees instead of ours and no compliance cost (PRICES.md \
         §14)."
            .to_string(),
    ];
    ProjectDoc {
        projection: project::project(&assumptions, &costs),
        assumptions,
        costs,
        break_even,
        notes,
    }
}

// ---- finance datev, finance deadlines (documents) ------------------------------------------

/// `finance datev --from D --to D --out FILE`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DatevDoc {
    pub from: String,
    pub to: String,
    pub file: String,
    pub entries: usize,
    pub bytes: usize,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

/// The upcoming deadlines.
pub fn deadlines_doc(
    today: Day,
    cfg: &FinanceConfig,
    settings: &BTreeMap<String, String>,
    entries: &[Entry],
    filings: &[FiledRow],
) -> DeadlinesDoc {
    DeadlinesDoc {
        today: today.to_string(),
        deadlines: deadline_rows(today, cfg, settings, entries, filings),
        notes: vec![
            "The UStVA's 10th and the ZM's 25th move to the next working day (§ 108 (3) AO); the \
             OSS return and its payment at the end of the month do not (PRICES.md §27)."
                .to_string(),
            "Record each filing with `finance filed <kind> <period> --reference ..`: later OSS \
             corrections need the figures as filed."
                .to_string(),
        ],
    }
}

// ---- reading Turso -----------------------------------------------------------------------------

/// A Turso error of a read of a tax or books table: a table or a column the database lacks is a
/// refusal that names the way out (`azctl schema apply`) and never "no rows" (X-AR3-N6, class A):
/// an empty journal, no settings, no filings, no anchors or no books record read from a database
/// that is not whole would be declared, exported and anchored as the books. The tables are
/// tax.sql's and control.sql's, which `schema apply` makes, so a database that lacks one is behind
/// or damaged, never new.
fn gap(e: HranaError, what: &str) -> anyhow::Error {
    super::schema::hint(e, what)
}

/// The journal between `from` and `to` (everything when none), in `seq` order. A database without
/// the journal refuses ([`gap`]).
pub async fn load_journal(
    ctl: &Ctl,
    from: Option<Day>,
    to: Option<Day>,
) -> anyhow::Result<Vec<Entry>> {
    let (from, to) = (from.map_or(i64::MIN, |d| d.0), to.map_or(i64::MAX, |d| d.0));
    let sql = "select * from tax_journal where day >= ? and day <= ? order by seq";
    let rows = ctl
        .client
        .query(sql, args![from, to])
        .await
        .map_err(|e| gap(e, "the tax journal is missing"))?;
    let entries: Vec<Entry> = rows.iter().filter_map(azlin_token::tax::entry_of).collect();
    if entries.len() != rows.len() {
        let bad = rows.len() - entries.len();
        let why = format!("{bad} tax_journal row(s) do not parse");
        return Err(out::err(out::FAILED, why));
    }
    Ok(entries)
}

/// `tax_settings`, by key.
pub async fn load_settings(ctl: &Ctl) -> anyhow::Result<BTreeMap<String, String>> {
    let sql = "select key, value from tax_settings";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| gap(e, "the tax settings table is missing"))?;
    let pair = |r: Row<'_>| (r.str("key"), r.str("value"));
    // the seal says nothing about taxes; the server asks it, and `finance settings` makes it
    let own = |(key, _): &(String, String)| key != tax_settings::SEAL_KEY;
    Ok(rows.iter().map(pair).filter(own).collect())
}

/// `tax_filings`, oldest first.
pub async fn load_filings(ctl: &Ctl) -> anyhow::Result<Vec<FiledRow>> {
    let sql = "select * from tax_filings order by id";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| gap(e, "the tax filings table is missing"))?;
    Ok(rows.iter().map(filed_row).collect())
}

fn filed_row(r: Row<'_>) -> FiledRow {
    FiledRow {
        id: r.i64("id"),
        return_kind: r.str("return_kind"),
        period: r.str("period"),
        figures: serde_json::from_str(&r.str("figures")).unwrap_or(Value::Null),
        journal_seq_to: r.i64("journal_seq_to"),
        filed_day: Day(r.i64("filed_day")).to_string(),
        reference: r.opt_str("reference"),
        paid_day: r.opt_i64("paid_day").map(|d| Day(d).to_string()),
        note: r.opt_str("note"),
    }
}

/// Everything the documents read.
struct Books {
    today: Day,
    cfg: FinanceConfig,
    entries: Vec<Entry>,
    settings: BTreeMap<String, String>,
    filings: Vec<FiledRow>,
}

async fn books(ctl: &Ctl) -> anyhow::Result<Books> {
    Ok(Books {
        today: Day::from_unix(now()),
        cfg: load_config()?,
        entries: load_journal(ctl, None, None).await?,
        settings: load_settings(ctl).await?,
        filings: load_filings(ctl).await?,
    })
}

/// `2026-10`, `2026-Q4`, `2026`.
pub fn period_arg(s: &str) -> anyhow::Result<Period> {
    Period::parse(s).ok_or_else(|| {
        let why = format!("{s:?} is no period: YYYY-MM, YYYY-Qn or YYYY");
        out::err(out::USAGE, why)
    })
}

/// `YYYY-MM-DD`.
pub fn day_arg(s: &str) -> anyhow::Result<Day> {
    let why = || out::err(out::USAGE, format!("{s:?} is no day: YYYY-MM-DD"));
    Day::parse(s).ok_or_else(why)
}

/// `123.45` (EUR) as cents.
pub fn euros_arg(s: &str) -> anyhow::Result<Cents> {
    let why = || out::err(out::USAGE, format!("{s:?} is no amount in EUR"));
    euros_to_cents(s).ok_or_else(why)
}

// ---- the read commands -------------------------------------------------------------------------

/// The entries the amounts due of `summary` and `deadlines` are computed over: the view the
/// returns themselves are declared in (a sale in another currency at the law's rate), so the
/// amount shown is the one `finance ustva`, `oss` and `filed` give. A deadline row over the
/// journal's settled euros showed an OSS amount that differed from the one to transfer. When the
/// ECB's rates cannot be read, the journal as it is and a note saying so (REVIEW28 C6-16).
pub fn amounts_entries(
    view: anyhow::Result<azlin_tax::fx::VatView>,
    raw: &[Entry],
) -> (Vec<Entry>, Vec<String>) {
    match view {
        Ok(v) => {
            let notes = v.missing.iter().map(|m| format!("missing rate: {m}")).collect();
            (v.entries, notes)
        }
        Err(e) => (
            raw.to_vec(),
            vec![format!(
                "the amounts due are computed from the euros the providers settled: the exchange rates the returns use could not be read ({e:#})"
            )],
        ),
    }
}

/// `finance summary [--year Y]`.
pub async fn summary(ctl: &Ctl, year: Option<i64>) -> anyhow::Result<SummaryDoc> {
    let b = books(ctl).await?;
    let year = year.unwrap_or_else(|| b.today.year());
    let (e, s, f) = (&b.entries, &b.settings, &b.filings);
    let mut doc = summary_doc(e, year, b.today, &b.cfg, s, f);
    let (amounts, notes) = amounts_entries(vat_view_for(e, b.today).await, e);
    doc.deadlines = deadline_rows(b.today, &b.cfg, s, &amounts, f)
        .into_iter()
        .take(6)
        .collect();
    doc.notes.extend(notes);
    Ok(doc)
}

/// `finance ustva <period> [--input-vat EUR] [--special-prepayment EUR]`.
pub async fn ustva(
    ctl: &Ctl,
    env: &str,
    period: &str,
    input_vat: Option<&str>,
    special_prepayment: Option<&str>,
    xml: Option<&str>,
    corrected: bool,
) -> anyhow::Result<UstvaDoc> {
    let (doc, _) = ustva_at(
        ctl,
        env,
        period,
        input_vat,
        special_prepayment,
        xml,
        corrected,
    )
    .await?;
    Ok(doc)
}

/// [`ustva`], and the last journal entry (`seq`) its figures cover: what a filing records as
/// `journal_seq_to`, from the same read that made the figures.
pub async fn ustva_at(
    ctl: &Ctl,
    env: &str,
    period: &str,
    input_vat: Option<&str>,
    special_prepayment: Option<&str>,
    xml: Option<&str>,
    corrected: bool,
) -> anyhow::Result<(UstvaDoc, i64)> {
    let period = period_arg(period)?;
    if let Period::Year(_) = period {
        return Err(out::err(out::USAGE, "the UStVA is a month or a quarter"));
    }
    let input_vat = input_vat.map(euros_arg).transpose()?;
    let special = special_prepayment.map(euros_arg).transpose()?.unwrap_or(0);
    let b = books(ctl).await?;
    // the newest row of the period: a corrected return is the one in effect
    let filed = newest_filing(&b.filings, "ustva", &period.to_string()).cloned();
    let (mut purchases, purchase_findings) =
        super::bookkeeping::purchase_vat(ctl, env, period).await?;
    if let Some(v) = input_vat {
        purchases.kz66_cents = v;
    }
    // sales in other currencies at the rates the law names
    let view = vat_view_for(&b.entries, b.today).await?;
    let mut doc = ustva_with_fx(
        ustva_doc_with(
            &view.entries,
            period,
            &purchases,
            special,
            &b.cfg,
            filed.clone(),
        ),
        &view,
    );
    let previous = match period {
        Period::Month(m) => Some(Period::Month(m.prev())),
        Period::Quarter(q) => Some(Period::Quarter(q.prev())),
        Period::Year(_) => None,
    };
    let prev = match previous {
        Some(p) => {
            let (pp, _) = super::bookkeeping::purchase_vat(ctl, env, p).await?;
            Some(returns::ustva_with(&view.entries, p, &pp, 0))
        }
        None => None,
    };
    let company = super::bookkeeping::company(&b.cfg);
    doc.checks = azlin_tax::elster::ustva_checks(
        &doc.figures,
        prev.as_ref(),
        filed.is_some() && !corrected,
        b.today,
        &company,
    );
    doc.purchase_findings = purchase_findings;
    let seq_to = view.entries.last().map_or(0, |e| e.seq);
    if let Some(path) = xml {
        if !view.missing.is_empty() {
            let why = format!(
                "no exchange rate for a sale in another currency: {}",
                view.missing.join("; ")
            );
            return Err(out::err(out::REFUSED, why));
        }
        let manufacturer = &b.cfg.company.manufacturer_id;
        let text =
            azlin_tax::elster::ustva_xml(&doc.figures, &company, manufacturer, b.today, corrected)
                .map_err(|e| out::err(out::REFUSED, e))?;
        // Mein ELSTER's upload takes ISO-8859-15; ERiC gets the UTF-8 text (`finance submit`)
        std::fs::write(path, azlin_tax::elster::upload_bytes(&text))?;
        doc.xml_path = Some(path.to_string());
    }
    Ok((doc, seq_to))
}

/// `finance oss <quarter> [--csv FILE]`.
pub async fn oss(ctl: &Ctl, quarter: &str, csv: Option<&str>) -> anyhow::Result<OssDoc> {
    let why = || out::err(out::USAGE, format!("{quarter:?} is no quarter: YYYY-Qn"));
    let q = Quarter::parse(quarter).ok_or_else(why)?;
    let b = books(ctl).await?;
    let filed = newest_filing(&b.filings, "oss", &q.to_string()).cloned();
    let view = vat_view_for(&b.entries, b.today).await?;
    let mut doc = with_fx(
        oss_doc(&view.entries, q, &declared_from(&b.filings), filed),
        &view,
    );
    if let (Some(path), Some(text)) = (csv, doc.csv.as_deref()) {
        std::fs::write(path, text)?;
        doc.csv_path = Some(path.to_string());
    }
    Ok(doc)
}

/// `finance datev --from D --to D --out FILE`.
pub async fn datev(ctl: &Ctl, from: &str, to: &str, file: &str) -> anyhow::Result<DatevDoc> {
    let (from, to) = (day_arg(from)?, day_arg(to)?);
    let cfg = load_config()?;
    let entries = load_journal(ctl, Some(from), Some(to)).await?;
    let text = azlin_tax::datev::batch(&entries, &cfg.datev, from, to, now())
        .map_err(|why| out::err(out::REFUSED, why))?;
    let bytes = azlin_tax::datev::cp1252(&text);
    std::fs::write(file, &bytes)?;
    let mut warnings = Vec::new();
    if cfg.datev.berater.is_empty() || cfg.datev.mandant.is_empty() {
        let w = "no Beraternummer / Mandantennummer in finance.toml [datev]: the advisor's import \
                 asks for them";
        warnings.push(w.to_string());
    }
    Ok(DatevDoc {
        from: from.to_string(),
        to: to.to_string(),
        file: file.to_string(),
        entries: entries.len(),
        bytes: bytes.len(),
        warnings,
        notes: vec![
            "A DATEV-Format Buchungsstapel (EXTF 700, format version 13, Windows-1252): the \
             advisor imports it. The accounts and tax keys are finance.toml's [datev]: confirm \
             them with the advisor and test-import the first batch (PRICES.md §30)."
                .to_string(),
        ],
    })
}

/// `finance journal [--from D] [--to D]` (the whole chain is always verified).
pub async fn journal(
    ctl: &Ctl,
    from: Option<&str>,
    to: Option<&str>,
) -> anyhow::Result<JournalDoc> {
    let from = from.map(day_arg).transpose()?;
    let to = to.map(day_arg).transpose()?;
    let all = load_journal(ctl, None, None).await?;
    let mut doc = journal_doc(&all, from, to);
    let (anchored, problems) = check_anchors(ctl, &all).await?;
    doc.anchored = anchored;
    if !problems.is_empty() {
        doc.verified = false;
        doc.error.get_or_insert_with(|| problems[0].clone());
    }
    doc.anchor_problems = problems;
    Ok(doc)
}

/// `finance evidence [--days 90]`.
pub async fn evidence(ctl: &Ctl, days: azlin_proto::units::Days) -> anyhow::Result<EvidenceDoc> {
    let b = books(ctl).await?;
    Ok(evidence_doc(
        &b.entries,
        b.today,
        days.max(azlin_proto::units::Days::new(1)),
        &b.settings,
    ))
}

/// TEDB's standard rates on `day` (`finance rates --check`).
pub async fn tedb_rates(day: Day) -> Result<Vec<(Country, u32)>, String> {
    use azlin_tax::tedb;
    let client = azinit::util::http::build_client(std::time::Duration::from_secs(30));
    let answer = client
        .post(tedb::ENDPOINT)
        .header("content-type", "text/xml; charset=utf-8")
        .header("soapaction", format!("\"{}\"", tedb::SOAP_ACTION))
        .body(tedb::request(day))
        .send()
        .await
        .map_err(|e| format!("TEDB: {e}"))?;
    let status = answer.status();
    let text = azinit::util::http::text_capped(answer, azinit::util::http::ANSWER_MAX)
        .await
        .map_err(|e| format!("TEDB: {e}"))?;
    if !status.is_success() {
        return Err(format!("TEDB answered {status}"));
    }
    let rates = tedb::standard_rates(&text);
    if rates.is_empty() {
        return Err("TEDB's answer holds no standard rates".into());
    }
    Ok(rates)
}

/// `finance rates [--check]`.
pub async fn rates_cmd(ctl: &Ctl, check: bool) -> anyhow::Result<RatesDoc> {
    let entries = load_journal(ctl, None, None).await?;
    let today = Day::from_unix(now());
    let answer = if check {
        Some(tedb_rates(today).await)
    } else {
        None
    };
    Ok(rates_doc(&entries, today, answer))
}

/// `finance deadlines`.
pub async fn deadlines_cmd(ctl: &Ctl) -> anyhow::Result<DeadlinesDoc> {
    let b = books(ctl).await?;
    let (e, s, f) = (&b.entries, &b.settings, &b.filings);
    let (amounts, notes) = amounts_entries(vat_view_for(e, b.today).await, e);
    let mut doc = deadlines_doc(b.today, &b.cfg, s, &amounts, f);
    doc.notes.extend(notes);
    Ok(doc)
}

/// Every server of the providers that price theirs, as costs (the recorded fixtures in dev); the
/// source of each is its provider's name.
async fn provider_costs(api: &Api, cfg: &FinanceConfig) -> anyhow::Result<Vec<CostLine>> {
    let mut out = Vec::new();
    for p in providers::configured::able(&api.cfg, &api.env, Capability::Costs) {
        let costs = providers::adapter_of(&p)?
            .costs(api, &p, &cfg.costs.cloud_types)
            .await
            .map_err(|e| e.context(format!("provider {}", p.name)))?;
        out.extend(costs.into_iter().map(|c| CostLine {
            name: c.name,
            source: p.name.clone(),
            monthly_cents: c.monthly_cents.unwrap_or(0),
            note: c.note,
        }));
    }
    Ok(out)
}

/// `finance costs`.
pub async fn costs(api: &Api) -> anyhow::Result<CostsDoc> {
    let cfg = load_config()?;
    let servers = if cfg.costs.providers {
        provider_costs(api, &cfg)
            .await
            .map_err(|e| format!("{e:#}"))
    } else {
        Ok(Vec::new())
    };
    Ok(costs_doc(&cfg, servers))
}

/// `finance costs [--month M] [--model ...]`: the configured costs, the month's actual costs from
/// the books, and with `--model` the cost model's break-even and runway.
pub async fn costs_with_books(
    api: &Api,
    ctl: &Ctl,
    env: &str,
    a: &super::bookkeeping::CostsArgs,
) -> anyhow::Result<CostsDoc> {
    let mut doc = costs(api).await?;
    let (month, vat, model, findings) = super::bookkeeping::costs_extra(ctl, env, a).await?;
    doc.month = Some(month);
    doc.purchase_vat = Some(vat);
    doc.model = model;
    doc.findings = findings;
    Ok(doc)
}

/// `finance project [...]`.
pub async fn project_cmd(ctl: &Ctl, api: &Api, o: &ProjectOverrides) -> anyhow::Result<ProjectDoc> {
    let costs = costs(api).await?;
    let cfg = load_config()?;
    let entries = load_journal(ctl, None, None).await?;
    let vat = journal_vat(&entries, Day::from_unix(now()));
    // the prices new customers pay now; before any ladder is signed, the default draft's
    let signed = super::prices::active_ladder(ctl, &ctl.env).await?;
    let unsigned = signed.is_none();
    let ladder = signed
        .or_else(|| azlin_proto::prices::seed("default"))
        .ok_or_else(|| anyhow::anyhow!("no price ladder"))?;
    let mut doc = project_doc(&cfg, o, &ladder, costs.monthly_cents, vat);
    if unsigned {
        doc.notes.push(
            "No price ladder is signed yet: the prices are the default draft's (`azctl prices apply`)."
                .to_string(),
        );
    }
    Ok(doc)
}

// ---- the actions -----------------------------------------------------------------------------

/// `finance post [--dry-run]`: books what the token server's tick has not yet.
pub async fn post(ctl: &Ctl, dry_run: bool) -> anyhow::Result<Action> {
    let sql = "select count(*) as n from payment_events where kind in \
               ('paid', 'sepa_return', 'chargeback', 'refund') and id > \
               (select coalesce(max(event_id), 0) from tax_journal)";
    // a database without the journal refuses ([`gap`]): "every event is pending" was the plan over a
    // journal that is not there, and the post that followed made the tables in the token server's
    // way (X-AR3-N6); the tables are `schema apply`'s
    let pending = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| gap(e, "the payment events or the tax journal are missing"))?
        .first()
        .map_or(0, |r| r.i64("n"));
    let summary = format!("Post {pending} payment event(s) into the tax journal");
    let mut a = Action::new("finance post", dry_run, summary);
    a.steps.push(
        "book every paid and reversal event after the journal's last one, in order, sealed into \
         the hash chain (PRICES.md §29)"
            .into(),
    );
    let tick = "the token server's tick does the same on its own; this catches up";
    a.steps.push(tick.to_string());
    a.details = json!({ "pending": pending });
    if dry_run {
        return Ok(a);
    }
    let trust = Trust::Masters(ctl.token_masters()?);
    let posted = azlin_token::tax::post(&ctl.client, &trust, now()).await?;
    let detail = format!("{posted} entries");
    ctl.log_done("ctl", "finance-post", Some(&detail)).await;
    a.finish(json!({ "posted": posted }));
    Ok(a)
}

/// What `finance filed` records.
#[derive(Debug, Clone, Default)]
pub struct FiledArgs {
    /// `ustva` | `oss` | `zm` | `ust_annual`.
    pub kind: String,
    pub period: String,
    pub reference: Option<String>,
    pub paid: Option<String>,
    pub note: Option<String>,
    pub input_vat: Option<String>,
    pub special_prepayment: Option<String>,
    /// The return replaces the one recorded for the period (a corrected UStVA): a new row that is
    /// then the return in effect, not a refusal (REVIEW28 C6-2).
    pub corrected: bool,
}

/// What `finance filed` does with the return it is told about, given the newest row of the same
/// kind and period (REVIEW28 C6-2). `tax_filings` is append-only and has no unique key, so the
/// command decides: a second row for a period used to be a warning nobody saw, and recording the
/// payment day of a UStVA (the only way, since no command sets `paid_day`) made one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilingPlan {
    /// A new row: the first filing of the period, or a corrected UStVA.
    Insert,
    /// The newest row lacks what the arguments give (the payment day, the reference, a note):
    /// fill it in. Its figures stay the figures as filed.
    UpdatePayment { id: i64 },
    /// The period is recorded already, and why that stays.
    Refuse(String),
}

/// [`FilingPlan`] of recording the return `a` names (`paid`: its parsed payment day), where
/// `existing` is the newest row of that kind and period.
#[must_use]
pub fn filing_plan(existing: Option<&FiledRow>, a: &FiledArgs, paid: Option<Day>) -> FilingPlan {
    let Some(f) = existing else {
        return FilingPlan::Insert;
    };
    let refuse = |why: &str| {
        FilingPlan::Refuse(format!(
            "a {} return of {} is recorded already as #{}: {why}",
            f.return_kind, f.period, f.id
        ))
    };
    if a.corrected {
        return if a.kind == "ustva" {
            FilingPlan::Insert
        } else {
            refuse("only a UStVA is corrected (--corrected); an OSS quarter is filed once, its corrections go into a later quarter's return")
        };
    }
    // a recorded fact is not changed: what the arguments give must be what the row says, or new
    let paid = paid.map(|d| d.to_string());
    let differs = |given: Option<&String>, held: Option<&String>| matches!((given, held), (Some(g), Some(h)) if g != h);
    if differs(paid.as_ref(), f.paid_day.as_ref())
        || differs(a.reference.as_ref(), f.reference.as_ref())
        || differs(a.note.as_ref(), f.note.as_ref())
    {
        return refuse("it says something else than you give, and a recorded fact is not changed (a corrected UStVA is recorded with --corrected)");
    }
    let adds = (paid.is_some() && f.paid_day.is_none())
        || (a.reference.is_some() && f.reference.is_none())
        || (a.note.is_some() && f.note.is_none());
    if adds {
        FilingPlan::UpdatePayment { id: f.id }
    } else {
        refuse(match a.kind.as_str() {
            "ustva" => "a corrected UStVA is recorded with --corrected",
            "oss" => {
                "an OSS quarter is filed once, its corrections go into a later quarter's return"
            }
            _ => "it is recorded once",
        })
    }
}

/// A `tax_filings` row to write: the return as it was computed and, for a transmission, as it went
/// out.
#[derive(Debug, Clone, PartialEq)]
pub struct FilingRow {
    pub kind: String,
    pub period: String,
    pub figures: Value,
    pub journal_seq_to: i64,
    pub filed_day: Day,
    pub reference: Option<String>,
    pub paid: Option<Day>,
    pub note: Option<String>,
}

/// Writes the row, once. Tried three times like `log_done`; the insert holds only while no row of
/// the same kind, period, figures, journal entry, day, reference and note exists, so an attempt
/// whose answer was lost and that did apply is found again by the next one instead of written
/// twice (and the unique index `tax_filings_once` refuses a second row of that key whatever its
/// figures: the same filing with other figures is a refusal, not a second row). (A corrected return
/// with the same figures is another row by its own reference.) The payment day is not part of that
/// key, so the row found must say the day `r` names ([`paid_day_recorded`]): an identical row
/// without it is not a success of this call (REVIEW28-delta MONEY-APPS-5). The row carries its
/// anchor ([`anchor_for`], REVIEW28 T2-15): this environment's audit key signs it with the journal's
/// hash at the entry it covers. The row's id.
pub async fn record_filed(ctl: &Ctl, r: &FilingRow) -> anyhow::Result<i64> {
    azlin_token::tax::ensure_tables(&ctl.client).await?;
    let figures = r.figures.to_string();
    let anchor = {
        let key = super::audit::audit_key(&ctl.env)?;
        let head = journal_hash_at(ctl, r.journal_seq_to).await?;
        let books = books_head(ctl).await?;
        // the key's public half is registered before the row that names it: `finance journal`
        // checks the anchor against `operator_keys`
        let who = super::control::operator();
        ctl.client
            .execute(
                "insert or ignore into operator_keys(key_id, pubkey, name, added_at) values(?,?,?,?)",
                args![
                    key.id.clone(),
                    key.pubkey.clone(),
                    who.trim_start_matches("ctl:"),
                    now()
                ],
            )
            .await?;
        anchor_for(&key, r, &figures, head, books)
    };
    let same = "return_kind = ? and period = ? and figures = ? and journal_seq_to = ? \
                and filed_day = ? and coalesce(reference, '') = ? and coalesce(note, '') = ?";
    let insert = format!(
        "insert into tax_filings(return_kind, period, figures, journal_seq_to, filed_day, \
         reference, paid_day, note, anchor) select ?, ?, ?, ?, ?, ?, ?, ?, ? where not exists \
         (select 1 from tax_filings where {same})"
    );
    let find =
        format!("select id, paid_day from tax_filings where {same} order by id desc limit 1");
    let key = || {
        args![
            r.kind.clone(),
            r.period.clone(),
            figures.clone(),
            r.journal_seq_to,
            r.filed_day.0,
            r.reference.clone().unwrap_or_default(),
            r.note.clone().unwrap_or_default()
        ]
    };
    let mut last: Option<HranaError> = None;
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(500 * attempt)).await;
        }
        let mut row = args![
            r.kind.clone(),
            r.period.clone(),
            figures.clone(),
            r.journal_seq_to,
            r.filed_day.0,
            r.reference.clone(),
            r.paid.map(|d| d.0),
            r.note.clone(),
            anchor.clone()
        ];
        row.extend(key());
        // the read-back is part of the attempt: a row that was written and whose id could not be
        // read is found by the next attempt, not reported as a filing that is not recorded
        let attempt = async {
            ctl.client.query(&insert, row).await?;
            let found = ctl.client.query(&find, key()).await?;
            Ok::<_, HranaError>(found.first().map(|x| (x.i64("id"), x.opt_i64("paid_day"))))
        }
        .await;
        match attempt {
            Ok(Some((id, held))) => return paid_day_recorded(r, id, held).map(|()| id),
            Ok(None) => {
                return Err(anyhow::anyhow!(
                    "the filing was written and is not there to read"
                ))
            }
            // the same filing is recorded already, with other figures: the unique key refuses it
            // (and it would again), it is no outage to try three times
            Err(e) if e.kind() == Some(azlin_proto::hrana::StmtKind::Unique) => {
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "a {} return for {} with this reference, day and journal entry is recorded already with other figures: a correction is recorded with its own reference (--corrected)",
                        r.kind, r.period
                    ),
                ));
            }
            Err(e) => last = Some(e),
        }
    }
    match last {
        Some(e) => Err(e.into()),
        None => Err(anyhow::anyhow!("the filing was not written")),
    }
}

/// Whether the row `id` the insert of `r` found (`held`: its payment day) says the payment day
/// `r` names. `finance filed ustva P --corrected --paid D` repeated, or a typo in a first `--paid`
/// fixed, plans an insert whatever the newest row says; the insert found the identical row, wrote
/// nothing and the command printed "done" - `tax_payments_of` then books no payment, or the old
/// day. Refused, with the command that adds the day to that row.
fn paid_day_recorded(r: &FilingRow, id: i64, held: Option<i64>) -> anyhow::Result<()> {
    let Some(want) = r.paid else {
        return Ok(());
    };
    if held == Some(want.0) {
        return Ok(());
    }
    let why = match held {
        None => format!(
            "without a payment day, so {want} was not written: add it to that row with `azctl finance filed {} {} --paid {want}` (without --corrected)",
            r.kind, r.period
        ),
        Some(d) => format!(
            "with the payment day {}, so {want} was not written: a recorded payment day is not changed",
            Day(d)
        ),
    };
    Err(out::err(
        out::REFUSED,
        format!(
            "the {} return for {} is recorded already as #{id} {why}",
            r.kind, r.period
        ),
    ))
}

/// Fills in what row `f` lacks and `a` gives (the payment day, the reference, a note), as one
/// compare-and-set: the row must still be as it was read. The figures are not touched.
async fn update_filed(
    ctl: &Ctl,
    f: &FiledRow,
    a: &FiledArgs,
    paid: Option<Day>,
) -> anyhow::Result<()> {
    use azlin_proto::hrana::{Stmt, Tx, TxError, Value};
    let held_paid = f.paid_day.as_deref().and_then(Day::parse).map(|d| d.0);
    let mut sql =
        String::from("update tax_filings set paid_day = ?, reference = ?, note = ? where id = ?");
    let mut row = args![
        paid.map(|d| d.0).or(held_paid),
        a.reference.clone().or_else(|| f.reference.clone()),
        a.note.clone().or_else(|| f.note.clone()),
        f.id
    ];
    // still as it was read
    let mut guard = |column: &str, held: Option<Value>| match held {
        Some(v) => {
            sql.push_str(&format!(" and {column} = ?"));
            row.push(v);
        }
        None => sql.push_str(&format!(" and {column} is null")),
    };
    guard("paid_day", held_paid.map(Value::from));
    guard("reference", f.reference.clone().map(Value::from));
    guard("note", f.note.clone().map(Value::from));
    let mut tx = Tx::new();
    tx.cas(
        Stmt::new(sql, row),
        format!(
            "{} {} (#{}) changed meanwhile: run it again",
            f.return_kind, f.period, f.id
        ),
    );
    match ctl.client.commit(&tx).await {
        Ok(_) => Ok(()),
        Err(TxError::Refused(why)) => Err(out::err(out::REFUSED, why)),
        Err(TxError::Failed(e)) => Err(e.into()),
    }
}

/// The figures of a return as they are filed now.
fn figures_of(
    b: &Books,
    a: &FiledArgs,
    period: Period,
    purchases: Option<&azlin_tax::purchases::PurchaseVat>,
) -> anyhow::Result<Value> {
    let (kind, given) = (&a.kind, &a.period);
    let wrong = || out::err(out::USAGE, format!("{kind} takes no period {given}"));
    Ok(match (a.kind.as_str(), period) {
        ("ustva", Period::Month(_) | Period::Quarter(_)) => {
            let input = a
                .input_vat
                .as_deref()
                .map(euros_arg)
                .transpose()?
                .unwrap_or(0);
            let special = a.special_prepayment.as_deref().map(euros_arg).transpose()?;
            let mut p = purchases.cloned().unwrap_or_default();
            if a.input_vat.is_some() || purchases.is_none() {
                p.kz66_cents = input;
            }
            let u = returns::ustva_with(&b.entries, period, &p, special.unwrap_or(0));
            serde_json::to_value(u)?
        }
        ("oss", Period::Quarter(q)) => {
            let declared = declared_from(&b.filings);
            serde_json::to_value(returns::oss(&b.entries, q, &declared))?
        }
        ("zm", Period::Quarter(q)) => json!({ "lines": returns::zm(&b.entries, q) }),
        ("ust_annual", Period::Year(y)) => {
            let (from, to) = (Day::from_ymd(y, 1, 1), Day::from_ymd(y, 12, 31));
            serde_json::to_value(returns::summary(&b.entries, from, to))?
        }
        // the company's yearly filings and the one-time register entry: what matters is that
        // and when they were done, with their reference
        ("kst" | "gewst" | "ebilanz" | "statements" | "adoption" | "deposit", Period::Year(y)) => {
            json!({ "kind": a.kind, "year": y })
        }
        ("transparency", _) => json!({ "kind": a.kind }),
        (
            "ustva" | "oss" | "zm" | "ust_annual" | "kst" | "gewst" | "ebilanz" | "statements"
            | "adoption" | "deposit",
            _,
        ) => return Err(wrong()),
        _ => {
            let why = format!(
                "{:?}: ustva, oss, zm, ust_annual, kst, gewst, ebilanz, statements, adoption, \
                 deposit or transparency",
                a.kind
            );
            return Err(out::err(out::USAGE, why));
        }
    })
}

/// `finance filed <kind> <period> --reference R [--paid D] [--note ..] [--corrected]`: the return
/// as filed. A period recorded already is not recorded again ([`filing_plan`]): the payment day of a
/// filed return is added to its row, a corrected UStVA is a new row that is then in effect.
pub async fn filed(
    ctl: &Ctl,
    env: &str,
    a: &FiledArgs,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let period = period_arg(&a.period)?;
    let paid = a.paid.as_deref().map(day_arg).transpose()?;
    let mut b = books(ctl).await?;
    let name = period.to_string();
    let existing = newest_filing(&b.filings, &a.kind, &name).cloned();
    let plan = filing_plan(existing.as_ref(), a, paid);
    match (&plan, &existing) {
        (FilingPlan::Refuse(why), _) => return Err(out::err(out::REFUSED, why.clone())),
        // the row's figures stay the figures as filed: nothing is computed again
        (FilingPlan::UpdatePayment { .. }, Some(f)) => {
            return add_to_filed(ctl, f, a, paid, yes, dry_run).await;
        }
        _ => {}
    }
    // a return's figures declare sales in other currencies at the rates the law names
    let mut fx_rates = Vec::new();
    if matches!(a.kind.as_str(), "ustva" | "oss" | "ust_annual") {
        let view = vat_view_for(&b.entries, b.today).await?;
        if !view.missing.is_empty() {
            let why = format!(
                "no exchange rate for a sale in another currency: {}",
                view.missing.join("; ")
            );
            return Err(out::err(out::REFUSED, why));
        }
        fx_rates = view.rates.clone();
        b.entries = view.entries;
    }
    // a UStVA is filed with the purchase side of the books' invoices
    let purchases = match (a.kind.as_str(), period) {
        ("ustva", Period::Month(_) | Period::Quarter(_)) => {
            Some(super::bookkeeping::purchase_vat(ctl, env, period).await?.0)
        }
        _ => None,
    };
    let figures = figures_of(&b, a, period, purchases.as_ref())?;
    let seq_to = b.entries.last().map_or(0, |e| e.seq);
    let summary = format!(
        "Record the {} return for {} as filed{}",
        a.kind,
        period,
        a.reference
            .as_deref()
            .map(|r| format!(" (reference {r})"))
            .unwrap_or_default()
    );
    let mut act = Action::new("finance filed", dry_run, summary);
    act.steps.push(format!(
        "keep the figures as filed (journal entries up to #{seq_to}) in tax_filings"
    ));
    let later = "later OSS corrections of this quarter build on these figures";
    act.steps.push(later.to_string());
    if let Some(f) = &existing {
        act.warnings.push(format!(
            "a corrected UStVA: this row replaces #{} as the return in effect; the payment booked for the earlier one is netted against it",
            f.id
        ));
    }
    if a.reference.is_none() && existing.as_ref().is_none_or(|f| f.reference.is_none()) {
        let none = "no reference: the BZSt's reference number or the ELSTER ticket";
        act.warnings.push(none.to_string());
    }
    act.details = json!({
        "kind": a.kind,
        "period": period.to_string(),
        "reference": a.reference,
        "paid_day": paid.map(|d| d.to_string()),
        "journal_seq_to": seq_to,
        "figures": figures,
        "fx_rates": fx_rates,
        "replaces": existing.as_ref().map(|f| f.id),
    });
    if dry_run {
        return Ok(act);
    }
    let question = format!("record the {} return for {period} as filed?", a.kind);
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let row = FilingRow {
        kind: a.kind.clone(),
        period: name,
        figures,
        journal_seq_to: seq_to,
        filed_day: b.today,
        reference: a.reference.clone(),
        paid,
        note: a.note.clone(),
    };
    let id = record_filed(ctl, &row).await?;
    let detail = format!("{} {period}", a.kind);
    ctl.log_done("ctl", "finance-filed", Some(&detail)).await;
    act.finish(json!({ "id": id }));
    Ok(act)
}

/// `finance filed` of a period recorded already, with a payment day, a reference or a note the
/// row lacks: they are added to the row, whose figures stay the figures as filed.
async fn add_to_filed(
    ctl: &Ctl,
    f: &FiledRow,
    a: &FiledArgs,
    paid: Option<Day>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let summary = format!(
        "Add to the {} return for {} (row #{}): {}",
        f.return_kind,
        f.period,
        f.id,
        [
            paid.map(|d| format!("paid {d}")),
            a.reference.as_ref().map(|r| format!("reference {r}")),
            a.note.as_ref().map(|_| "a note".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    );
    let mut act = Action::new("finance filed", dry_run, summary);
    act.steps.push(format!(
        "fill in what row #{} lacks; its figures, filed on {}, stay as they are",
        f.id, f.filed_day
    ));
    act.details = json!({
        "kind": f.return_kind,
        "period": f.period,
        "id": f.id,
        "paid_day": paid.map(|d| d.to_string()),
        "reference": a.reference,
    });
    if dry_run {
        return Ok(act);
    }
    let question = format!(
        "add this to the {} return for {} (row #{})?",
        f.return_kind, f.period, f.id
    );
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    update_filed(ctl, f, a, paid).await?;
    let detail = format!("{} {} #{}", f.return_kind, f.period, f.id);
    ctl.log_done("ctl", "finance-filed-paid", Some(&detail))
        .await;
    act.finish(json!({ "id": f.id }));
    Ok(act)
}

/// What `finance settings` changes.
#[derive(Debug, Clone, Default)]
pub struct SettingsArgs {
    pub oss_since: Option<String>,
    pub taxation: Option<String>,
    pub sell: Vec<String>,
    pub block: Vec<String>,
    /// `CC:rate` (per mille): registered in a jurisdiction outside the EU, its VAT charged at
    /// checkout from now on; `CC:0` ends it.
    pub register: Vec<String>,
    /// `CUR=<letter>`: the tax office's permission for a currency without an official rate
    /// (§ 16 (6) S. 3 UStG); `CUR=` withdraws it.
    pub settlement_rate: Vec<String>,
}

/// The `(key, value)` pairs of `a`, checked: a day, `ist` / `soll`, countries outside the EU
/// (blocking a member state is not allowed, Regulation (EU) 2018/302 Art. 4).
pub fn settings_changes(a: &SettingsArgs) -> anyhow::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    if let Some(d) = &a.oss_since {
        out.push(("oss_since".to_string(), day_arg(d)?.to_string()));
    }
    if let Some(t) = &a.taxation {
        let t = t.trim().to_ascii_lowercase();
        if t != "ist" && t != "soll" {
            return Err(out::err(out::USAGE, "--taxation ist or soll"));
        }
        out.push(("taxation".to_string(), t));
    }
    let lists = [(&a.sell, "sell"), (&a.block, "block")];
    for (codes, policy) in lists {
        for code in codes {
            let why = || out::err(out::USAGE, format!("{code:?} is no country code"));
            let c = Country::parse(code).ok_or_else(why)?;
            if let country::VatArea::Eu(_) = country::vat_area(c) {
                let why = format!("{c} is in the EU VAT area: sold through the OSS");
                return Err(out::err(out::REFUSED, why));
            }
            let key = format!("{}{c}", azlin_token::tax::POLICY_PREFIX);
            out.push((key, policy.to_string()));
        }
    }
    for r in &a.register {
        let bad = || out::err(out::USAGE, format!("{r:?}: CC:rate in per mille (GB:200)"));
        let (code, rate) = r.split_once(':').ok_or_else(bad)?;
        let c = Country::parse(code).ok_or_else(bad)?;
        let rate: u32 = rate.trim().parse().map_err(|_| bad())?;
        if rate > 1000 {
            return Err(bad());
        }
        if let country::VatArea::Eu(_) = country::vat_area(c) {
            let why = format!("{c} is in the EU VAT area: its VAT goes through the OSS");
            return Err(out::err(out::REFUSED, why));
        }
        let key = format!("{}{c}", azlin_token::tax::REGISTERED_PREFIX);
        out.push((key, rate.to_string()));
    }
    for s in &a.settlement_rate {
        let bad = || {
            out::err(out::USAGE, format!("{s:?}: CUR=<the tax office's letter> (ARS=Finanzamt X, 2026-11-02, St.-Nr. ...)"))
        };
        let (code, letter) = s.split_once('=').ok_or_else(bad)?;
        let code = code.trim().to_ascii_uppercase();
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(bad());
        }
        if azlin_token::tax::officially_quoted(&code) {
            let why = format!("{code} has an official rate (the ECB's, the BMF's monthly average): no permission is needed");
            return Err(out::err(out::REFUSED, why));
        }
        let letter = letter.trim();
        if letter.contains('\n') || letter.chars().count() > 200 {
            return Err(out::err(
                out::USAGE,
                "the letter's reference: one line, up to 200 characters",
            ));
        }
        out.push((
            format!("{}{code}", azlin_token::tax::S3_PERMISSION_PREFIX),
            letter.to_string(),
        ));
    }
    Ok(out)
}

/// `rate` per mille as a percentage with one decimal (`200` is `20.0`).
fn per_mille_text(rate: u32) -> String {
    format!("{}.{}", rate / 10, rate % 10)
}

/// What the registrations of `a` (`CC:rate`) say against the jurisdictions table: a rate that is
/// not the table's, a table rate that is no whole per mille, a jurisdiction the table lacks.
/// `GB:20` for `GB:200` made the checkout charge 2 % VAT to every buyer from then on, and the
/// confirm question said only "change the tax settings?" (REVIEW28 C6-15). A registration at 0
/// ends it and is not compared.
pub fn register_warnings(table: &azlin_tax::jurisdictions::Table, a: &SettingsArgs) -> Vec<String> {
    let mut out = Vec::new();
    for r in &a.register {
        // settings_changes refused what does not parse
        let Some((code, rate)) = r.split_once(':') else {
            continue;
        };
        let (Some(c), Ok(rate)) = (Country::parse(code), rate.trim().parse::<u32>()) else {
            continue;
        };
        if rate == 0 {
            continue;
        }
        let code = c.to_string();
        let Some(j) = table.get(&code) else {
            out.push(format!(
                "{code} is not in the jurisdictions table: {code}:{rate} is not checked (`finance jurisdictions`)"
            ));
            continue;
        };
        match azlin_tax::jurisdictions::checkout_rate_permille(j) {
            Some(want) if want == rate => {}
            Some(want) => out.push(format!(
                "{code}:{rate} charges {} % at checkout, the jurisdictions table says {} % ({code}:{want}; `finance jurisdictions --code {code}`)",
                per_mille_text(rate),
                per_mille_text(want)
            )),
            None => out.push(format!(
                "the table's rate for {code} is {} %, not a whole per mille: the checkout cannot charge it exactly, and {code}:{rate} ({} %) is not it",
                azlin_tax::jurisdictions::checkout_rate(j).percent_text(),
                per_mille_text(rate)
            )),
        }
    }
    out
}

/// The question a settings change asks: the register warnings in it, because a run without
/// `--dry-run` does not show the plan's warnings.
pub fn settings_question(register_warnings: &[String]) -> String {
    if register_warnings.is_empty() {
        "change the tax settings?".to_string()
    } else {
        format!(
            "change the tax settings? ({})",
            register_warnings.join("; ")
        )
    }
}

/// The settings that stay beside a change. Rows that do not carry the operator's seal are nobody's word: this command
/// signs none of them because it found them there, so they go, and the plan names each.
async fn kept_settings(
    ctl: &Ctl,
    masters: Vec<azlin_proto::master::MasterKey>,
    act: &mut Action,
) -> anyhow::Result<tax_settings::Settings> {
    let read = tax_settings::read(&ctl.client, &Trust::Masters(masters))
        .await
        .map_err(|e| gap(e, "the tax settings table is missing"))?;
    match read {
        Reading::Known(settings) => Ok(settings),
        Reading::NotThere => Ok(tax_settings::Settings::default()),
        Reading::NotOurs => {
            let mut there = load_settings(ctl).await?;
            there.remove(azlin_token::tiers::OPERATOR_CARD_KEY);
            let named: Vec<String> = there.iter().map(|(k, v)| format!("{k} = {v}")).collect();
            act.warnings.push(format!(
                "the settings in the database do not carry the operator's seal, so somebody else took a row away, added one or changed one. They are deleted, and only what you name now is set. There now: {}",
                if named.is_empty() { "no row but the seal".to_string() } else { named.join("; ") }
            ));
            Ok(tax_settings::Settings::default())
        }
    }
}

/// `finance settings [--oss-since D] [--taxation ist|soll] [--sell CC] [--block CC]`.
pub async fn set_settings(
    ctl: &Ctl,
    a: &SettingsArgs,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let changes = settings_changes(a)?;
    if changes.is_empty() {
        return Err(out::err(out::USAGE, "nothing to set"));
    }
    let summary = format!("Set {} tax setting(s)", changes.len());
    let mut act = Action::new("finance settings", dry_run, summary);
    for (k, v) in &changes {
        act.steps.push(format!("{k} = {v}"));
    }
    if a.oss_since.is_some() {
        act.warnings.push(
            "the OSS registration's first day: from it every EU consumer's sale is taxed in the \
             buyer's country (the EUR 10,000 threshold is waived, binding for two calendar \
             years; PRICES.md §18). Register at the BZSt first."
                .into(),
        );
    }
    // a registered rate is compared with the jurisdictions table's own
    let mut register_notes = Vec::new();
    if !a.register.is_empty() {
        match load_config().and_then(|cfg| super::abroad::load_table(&cfg.jurisdictions)) {
            Ok((table, _)) => register_notes.extend(register_warnings(&table, a)),
            Err(e) => register_notes.push(format!(
                "the jurisdictions table could not be read ({e:#}): the registered rates are not checked"
            )),
        }
    }
    act.warnings.extend(register_notes.iter().cloned());
    let map: BTreeMap<&str, &str> = changes
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    act.details = json!({ "settings": map });
    act.steps
        .push("seal all the settings together with the token master".into());
    let kept = match ctl.token_masters() {
        Ok(masters) => kept_settings(ctl, masters, &mut act).await?,
        // the plan of a computer without the master; the run needs it
        Err(_) if dry_run => return Ok(act),
        Err(e) => return Err(e),
    };
    if dry_run {
        return Ok(act);
    }
    let sure = config::confirm(&settings_question(&register_notes), yes)?;
    anyhow::ensure!(sure, "cancelled");
    azlin_token::tax::ensure_tables(&ctl.client).await?;
    let mut next = kept.rows().clone();
    for (k, v) in &changes {
        // a permission withdrawn is gone: the token server sells only with one on record
        if k.starts_with(azlin_token::tax::S3_PERMISSION_PREFIX) && v.is_empty() {
            next.remove(k);
        } else {
            next.insert(k.clone(), v.clone());
        }
    }
    let master = ctl.token_master()?;
    let all = tax_settings::Settings::of(next).replace(&master, Day::from_unix(now()));
    ctl.client.commit(&all).await?;
    ctl.log_done("ctl", "finance-settings", Some(&act.steps.join("; ")))
        .await;
    act.finish(json!({ "set": changes.len() }));
    Ok(act)
}

// ---- the text a person reads -----------------------------------------------------------------

fn eur(c: Cents) -> String {
    format!("EUR {}", money::euros(c))
}

fn deadline_lines(rows: &[DeadlineRow]) -> String {
    let mut out = String::new();
    for d in rows {
        let amount = d.amount_cents.map(eur).unwrap_or_default();
        let filed = if d.filed { "filed" } else { "" };
        out.push_str(&format!(
            "  {} {:<9} {:<10} ({} days) {amount} {filed}\n",
            d.due, d.filing, d.period, d.days_left
        ));
    }
    out
}

pub fn summary_text(d: &SummaryDoc) -> String {
    let mut out = format!(
        "{} - {}: {} sale(s), {} reversal(s); gross {}, net {}, VAT {}\n",
        d.from,
        d.to,
        d.sales,
        d.reversals,
        eur(d.gross_cents),
        eur(d.net_cents),
        eur(d.vat_cents)
    );
    out.push_str(&format!(
        "OSS since: {}; {} sale(s) for review, {} conflict(s)\n",
        d.oss_since.as_deref().unwrap_or("not registered"),
        d.review,
        d.conflicts
    ));
    for c in &d.countries {
        out.push_str(&format!(
            "  {} {:<14} gross {:>12} VAT {:>10}\n",
            c.country,
            c.scheme.as_str(),
            eur(c.gross_cents),
            eur(c.vat_cents)
        ));
    }
    for t in &d.thresholds {
        out.push_str(&format!(
            "threshold {}: {} of {} this year ({:.0} %), {} last year\n",
            t.name,
            eur(t.current_cents),
            eur(t.limit_cents),
            t.share * 100.0,
            eur(t.previous_cents)
        ));
    }
    for f in &d.foreign {
        out.push_str(&format!(
            "outside the EU: {} {:?}, {:.0} % of its threshold ({:?})\n",
            f.country,
            f.level,
            f.share * 100.0,
            f.policy
        ));
    }
    out.push_str("next deadlines:\n");
    out.push_str(&deadline_lines(&d.deadlines));
    for n in &d.notes {
        out.push_str(&format!("note: {n}\n"));
    }
    out
}

pub fn ustva_text(d: &UstvaDoc) -> String {
    let mut out = format!("UStVA {} (due {}):\n", d.period, d.due);
    for l in &d.lines {
        out.push_str(&format!("  Kz {:<7} {:>12}  {}\n", l.kz, l.value, l.label));
    }
    if let Some(f) = &d.filed {
        let (day, reference) = (&f.filed_day, f.reference.as_deref().unwrap_or("-"));
        out.push_str(&format!("filed on {day} ({reference})\n"));
    }
    for c in &d.checks {
        out.push_str(&format!("{:?}: {}\n", c.level, c.text));
    }
    for f in &d.purchase_findings {
        out.push_str(&format!("invoice: {f}\n"));
    }
    if let Some(p) = &d.xml_path {
        out.push_str(&format!("ELSTER XML written to {p}\n"));
    }
    for n in &d.notes {
        out.push_str(&format!("note: {n}\n"));
    }
    out
}

pub fn oss_text(d: &OssDoc) -> String {
    let r = &d.ret;
    let total = eur(r.total_vat_cents);
    let mut out = format!("OSS {} (due {}), to pay {total}:\n", d.quarter, d.due);
    for l in &r.lines {
        out.push_str(&format!(
            "  {} {} net {} VAT {} ({} entries)\n",
            l.country,
            money::rate_text(l.rate_permille),
            eur(l.net_cents),
            eur(l.vat_cents),
            l.entries
        ));
    }
    for c in &r.corrections {
        out.push_str(&format!(
            "  correction {} {}: {}\n",
            c.country,
            c.period,
            eur(c.delta_vat_cents)
        ));
    }
    match (&d.csv_path, &d.csv_error) {
        (Some(p), _) => out.push_str(&format!("CSV written to {p}\n")),
        (None, Some(e)) => out.push_str(&format!("no CSV: {e}\n")),
        (None, None) => {}
    }
    for n in &d.notes {
        out.push_str(&format!("note: {n}\n"));
    }
    out
}

pub fn datev_text(d: &DatevDoc) -> String {
    let mut out = format!(
        "DATEV batch {} - {}: {} booking(s), {} bytes in {}\n",
        d.from, d.to, d.entries, d.bytes, d.file
    );
    for w in &d.warnings {
        out.push_str(&format!("warning: {w}\n"));
    }
    out
}

pub fn journal_text(d: &JournalDoc) -> String {
    let mut out = String::new();
    for e in &d.entries {
        out.push_str(&format!(
            "#{:<5} {} {:<8} {:<15} {} {:>4} {:>12} {}\n",
            e.seq,
            e.day,
            e.kind,
            e.scheme,
            e.country,
            e.rate_permille,
            eur(e.gross_cents),
            e.evidence
        ));
    }
    let verdict = match &d.chain_error {
        None => "the chain verifies".to_string(),
        Some(e) => format!("THE CHAIN IS BROKEN: {e}"),
    };
    let (shown, total) = (d.entries.len(), d.total);
    out.push_str(&format!("{shown} of {total} entries; {verdict}\n"));
    if d.anchored > 0 || !d.anchor_problems.is_empty() {
        out.push_str(&format!(
            "{} filing(s) anchored by the audit key: {}\n",
            d.anchored,
            if d.anchor_problems.is_empty() {
                "every anchor holds".to_string()
            } else {
                format!("{} PROBLEM(S)", d.anchor_problems.len())
            }
        ));
        for p in &d.anchor_problems {
            out.push_str(&format!("  {p}\n"));
        }
    }
    out
}

pub fn evidence_text(d: &EvidenceDoc) -> String {
    let mut out = format!("{} sale(s) since {}\n", d.sales, d.from);
    let lists = [
        ("for review", &d.review),
        ("conflicts", &d.conflicts),
        ("in blocked countries", &d.blocked),
    ];
    for (what, rows) in lists {
        out.push_str(&format!("{what}: {}\n", rows.len()));
        for e in rows {
            let (seq, day, evidence) = (e.seq, &e.day, &e.evidence);
            let line = format!("  #{seq} {day} {evidence} {} {}\n", e.rule, e.country);
            out.push_str(&line);
        }
    }
    out
}

pub fn rates_text(d: &RatesDoc) -> String {
    let mut out = format!("standard rates on {}:\n", d.day);
    for r in &d.table {
        out.push_str(&format!(
            "  {} {:>6} since {} ({})\n",
            r.country,
            money::rate_text(r.rate_permille),
            r.since,
            r.source
        ));
    }
    for s in &d.straddling {
        out.push_str(&format!(
            "straddles: #{} {} paid {} for {} month(s): {} -> {} on {}, {} more VAT\n",
            s.seq,
            s.country,
            s.paid_day,
            s.months,
            s.from_permille,
            s.to_permille,
            s.change_day,
            eur(s.extra_vat_cents)
        ));
    }
    if let Some(c) = &d.check {
        match (&c.error, c.ok) {
            (Some(e), _) => out.push_str(&format!("TEDB check failed: {e}\n")),
            (None, true) => out.push_str("TEDB agrees with the table\n"),
            (None, false) => {
                for x in &c.differences {
                    out.push_str(&format!(
                        "TEDB DIFFERS: {} ours {:?} TEDB {:?}\n",
                        x.country, x.ours, x.tedb
                    ));
                }
            }
        }
    }
    out
}

pub fn deadlines_text(d: &DeadlinesDoc) -> String {
    format!("today {}:\n{}", d.today, deadline_lines(&d.deadlines))
}

pub fn costs_text(d: &CostsDoc) -> String {
    let mut out = String::new();
    for i in &d.items {
        let note = i.note.as_deref().unwrap_or_default();
        let amount = eur(i.monthly_cents);
        let line = format!("  {amount:>12}  {} [{}] {note}\n", i.name, i.source);
        out.push_str(&line);
    }
    out.push_str(&format!(
        "{} a month; {} per stored TB beyond it; {} a year for the VAT work\n",
        eur(d.monthly_cents),
        eur(d.per_tb_month_cents),
        eur(d.compliance_yearly_cents)
    ));
    if let Some(e) = &d.provider_error {
        out.push_str(&format!("the providers' servers not read: {e}\n"));
    }
    if let Some(m) = &d.month {
        out.push_str(&super::bookkeeping::month_text(m));
    }
    if let Some(model) = &d.model {
        out.push_str(&super::bookkeeping::model_text(model));
    }
    for f in &d.findings {
        out.push_str(&format!("finding: {f}\n"));
    }
    out
}

const PROJECT_HEAD: &str =
    "month  subscribers      gross        VAT       fees      costs     margin\n";

pub fn project_text(d: &ProjectDoc) -> String {
    let mut out = String::from(PROJECT_HEAD);
    for r in &d.projection.rows {
        out.push_str(&format!(
            "{:>5} {:>12.0} {:>10} {:>10} {:>10} {:>10} {:>10}\n",
            r.month,
            r.subscribers,
            money::euros(r.gross_cents),
            money::euros(r.vat_cents),
            money::euros(r.fees_cents),
            money::euros(r.costs_cents),
            money::euros(r.margin_cents)
        ));
    }
    let p = &d.projection;
    let (months, margin) = (p.rows.len(), eur(p.margin_cents));
    out.push_str(&format!("margin over {months} months: {margin}\n"));
    for m in &p.mor {
        out.push_str(&format!(
            "through {}: margin {} ({} more ourselves)\n",
            m.route.as_str(),
            eur(m.margin_cents),
            eur(m.ours_minus_mor_cents)
        ));
    }
    out
}

#[cfg(test)]
#[path = "finance_tests.rs"]
pub(crate) mod tests;
