//! `azctl finance` (iso/docs/TAX-PLAN.md §15): Azlin's own VAT from the tax journal - revenue by
//! period and country, the UStVA's Kennzahlen, the OSS return and its BZSt CSV, the DATEV batch
//! for the tax advisor, the evidence check, the rates table and its check against TEDB, the
//! filing calendar with the amounts to pay, the costs, and a revenue-vs-cost projection against
//! the merchants of record.
//!
//! azctl prepares; the operator files and pays (§10: no ERiC, no automatic submission). Everything
//! here reads the payment side only (D37). Not legal or tax advice (§16).

use std::collections::BTreeMap;
use std::path::PathBuf;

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
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config;

// ---- the settings file -----------------------------------------------------------------------

/// `~/.config/azlin/finance.toml`: what the books need besides Turso (no secrets).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FinanceConfig {
    pub filing: FilingConfig,
    pub datev: DatevSettings,
    pub costs: CostConfig,
    pub project: ProjectConfig,
}

/// How the returns are filed (TAX-PLAN.md §9).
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

/// The costs besides the Hetzner servers azctl reads from Robot and Cloud (TAX-PLAN.md §15).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CostConfig {
    /// Monthly costs: Cloudflare, Turso, B2, the domains, the tax advisor's bookkeeping, ...
    pub items: Vec<CostItem>,
    /// What a stored TB costs beyond the current fleet (0: the fleet is the cost).
    pub per_tb_month_cents: Cents,
    /// Doing the VAT ourselves, a year (TAX-PLAN.md §14's F: EUR 1,000-3,000).
    pub compliance_yearly_cents: Cents,
    /// Read the Hetzner servers and their prices from the APIs.
    pub hetzner: bool,
    /// Monthly net prices of Cloud server types (`cx22 = 399`): the servers list has none.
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
                item("Backblaze B2"),
                item("Domains"),
                item("Tax advisor (bookkeeping, UStVA)"),
            ],
            per_tb_month_cents: 0,
            compliance_yearly_cents: 200_000,
            hetzner: true,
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
    /// The tiers' shares of new subscribers (`tiers.rs` ids).
    pub mix: BTreeMap<String, f64>,
    /// `azlin_tax::fees::Route` names.
    pub route_monthly: String,
    pub route_yearly: String,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        let mix = [
            ("100GB", 30.0),
            ("500GB", 25.0),
            ("1TB", 25.0),
            ("2TB", 12.0),
            ("6TB", 6.0),
            ("12TB", 2.0),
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
    if !p.exists() {
        return Ok(FinanceConfig::default());
    }
    Ok(toml::from_str(&std::fs::read_to_string(&p)?)?)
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

/// What was declared for each member state and quarter: every filed OSS return's lines and the
/// corrections it filed (what a later correction's CSV row needs, TAX-PLAN.md §9).
pub fn declared_from(filings: &[FiledRow]) -> Vec<Declared> {
    let mut out = Vec::new();
    for f in filings.iter().filter(|f| f.return_kind == "oss") {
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
pub fn filing_settings(
    cfg: &FinanceConfig,
    settings: &BTreeMap<String, String>,
) -> FilingSettings {
    FilingSettings {
        ustva_monthly: cfg.filing.ustva_monthly,
        extension: cfg.filing.extension,
        oss: oss_since(settings).is_some(),
        zm: cfg.filing.zm,
    }
}

/// A deadline's filing as the documents and `tax_filings` name it.
fn filing_name(f: Filing) -> (&'static str, &'static str) {
    match f {
        Filing::Ustva => ("ustva", "ustva"),
        Filing::Oss => ("oss", "oss"),
        Filing::Zm => ("zm", "zm"),
        Filing::AnnualVat => ("annual_vat", "ust_annual"),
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

/// The upcoming deadlines (TAX-PLAN.md §9) with their amounts and whether they were filed.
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

/// A country's checkout policy: its `policy:<CC>` setting, else the launch default (TAX-PLAN.md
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
    /// Sales whose evidence needs the advisor's look (TAX-PLAN.md §3).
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

/// The summary of `year` (TAX-PLAN.md §15).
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
         (TAX-PLAN.md §10). Not legal or tax advice: TAX-PLAN.md §16 lists what the tax advisor \
         must confirm."
            .to_string(),
    ];
    if since.is_none() {
        notes.push(
            "No OSS registration recorded: EU consumers are taxed in Germany while the EUR \
             10,000 threshold holds (`finance settings --oss-since YYYY-MM-DD`, TAX-PLAN.md §2)."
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
/// window (TAX-PLAN.md §8).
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
}

/// The UStVA of `period` (TAX-PLAN.md §9).
pub fn ustva_doc(
    entries: &[Entry],
    period: Period,
    input_vat: Cents,
    special_prepayment: Cents,
    cfg: &FinanceConfig,
    filed: Option<FiledRow>,
) -> UstvaDoc {
    let figures = returns::ustva(entries, period, input_vat, special_prepayment);
    let (due, moved) = deadlines::ustva_due(period, cfg.filing.extension);
    let year = period.first_day().year();
    let mut notes = vec![
        format!(
            "Mein ELSTER, Formulare: Umsatzsteuer-Voranmeldung {year}, period {period}: type the \
             values below and submit; azctl never submits (TAX-PLAN.md §10)."
        ),
        "Kz 66 (input VAT) comes from the cost invoices: give it with --input-vat, or the \
         advisor enters it. Kz 39 only in the year's last return with the extension."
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
    vec![
        whole("81", KZ81, u.kz81_euros),
        cents("81 tax", KZ81_TAX, u.kz81_tax_cents),
        whole("45", KZ45, u.kz45_euros),
        whole("21", KZ21, u.kz21_euros),
        cents("66", KZ66, u.kz66_cents),
        cents("39", KZ39, u.kz39_cents),
        cents("83", KZ83, u.kz83_cents),
    ]
}

const KZ81: &str = "Steuerpflichtige Umsätze zu 19 % (Bemessungsgrundlage, volle EUR)";
const KZ81_TAX: &str = "Steuer darauf";
const KZ45: &str = "Übrige nicht steuerbare Umsätze (Leistungsort nicht im Inland)";
const KZ21: &str = "Nicht steuerbare sonstige Leistungen (§ 18b Satz 1 Nr. 2 UStG)";
const KZ66: &str = "Vorsteuerbeträge";
const KZ39: &str = "Anrechnung der Sondervorauszahlung";
const KZ83: &str = "Verbleibende Umsatzsteuer-Vorauszahlung (negativ: Erstattung)";

// ---- finance oss -----------------------------------------------------------------------------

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

/// The OSS return of `quarter` (TAX-PLAN.md §9).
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
             (TAX-PLAN.md §9). Then record it: finance filed oss {quarter} --reference ..."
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
    /// The whole chain verifies (TAX-PLAN.md §11).
    pub verified: bool,
    pub chain_error: Option<ChainError>,
    pub error: Option<String>,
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
    }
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
    /// Sales booked in a country we block (a manipulated checkout; refund by hand, TAX-PLAN.md §8).
    pub blocked: Vec<EntryRow>,
    /// Sales per resolution rule.
    pub rules: BTreeMap<String, usize>,
    pub notes: Vec<String>,
}

/// The evidence of the sales of the last `days` days (TAX-PLAN.md §3, §8).
pub fn evidence_doc(
    entries: &[Entry],
    today: Day,
    days: i64,
    settings: &BTreeMap<String, String>,
) -> EvidenceDoc {
    let from = today.plus(-days);
    let sales: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.kind != Kind::Reversal && within(e, from, today))
        .collect();
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    for e in &sales {
        *rules.entry(e.rule.as_str().to_string()).or_default() += 1;
    }
    let pick = |keep: &dyn Fn(&Entry) -> bool| -> Vec<EntryRow> {
        sales.iter().filter(|e| keep(***e)).map(|e| entry_row(e)).collect()
    };
    let blocked = |e: &Entry| {
        e.scheme == Scheme::NonEu && policy_of(settings, e.country) == foreign::Policy::Block
    };
    EvidenceDoc {
        days,
        from: from.to_string(),
        sales: sales.len(),
        review: pick(&|e| e.rule.needs_review()),
        conflicts: pick(&|e| e.conflict),
        blocked: pick(&blocked),
        rules,
        notes: vec![
            "Two of three country codes decide; under our uniform prices the declared country is \
             the fallback when all differ (TAX-PLAN.md §3). Review these with the tax advisor \
             periodically (§16 item 4)."
                .to_string(),
            "A sale in a blocked country means a manipulated checkout: refund it at the provider \
             (TAX-PLAN.md §8)."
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

/// A prepaid sale whose period straddles a rate change of its country (TAX-PLAN.md §6).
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
    let ends = e.day.plus(money::div_round(i128::from(months) * 365, 12) as i64);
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
    /// `hetzner-robot` | `hetzner-cloud` | `finance.toml`.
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
    pub hetzner_error: Option<String>,
    pub config_path: String,
}

/// The Hetzner servers as costs: each Robot server at its product's monthly net price, each Cloud
/// server at its type's price (`cloud_types`).
pub fn hetzner_lines(
    robot: &[Value],
    products: &[Value],
    cloud: &[Value],
    cloud_types: &BTreeMap<String, Cents>,
) -> Vec<CostLine> {
    let mut out = Vec::new();
    for s in robot {
        let product = s["product"].as_str().unwrap_or("?");
        let name = s["server_name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map_or_else(|| s["server_number"].to_string(), String::from);
        let price = robot_price(products, product);
        out.push(CostLine {
            name: format!("{name} ({product})"),
            source: "hetzner-robot".into(),
            monthly_cents: price.unwrap_or(0),
            note: price
                .is_none()
                .then(|| format!("no price for {product} in Robot's product list")),
        });
    }
    for s in cloud {
        let kind = s["server_type"]["name"].as_str().unwrap_or("?");
        let name = s["name"].as_str().unwrap_or("?");
        let listed = s["server_type"]["prices"][0]["price_monthly"]["net"].as_str();
        let price = cloud_types
            .get(kind)
            .copied()
            .or_else(|| listed.and_then(euros_to_cents));
        out.push(CostLine {
            name: format!("{name} ({kind})"),
            source: "hetzner-cloud".into(),
            monthly_cents: price.unwrap_or(0),
            note: price
                .is_none()
                .then(|| format!("no price for {kind} in finance.toml")),
        });
    }
    out
}

/// A Robot product's monthly net price (`{"price": {"net": "104.00"}}`), by name or id.
fn robot_price(products: &[Value], product: &str) -> Option<Cents> {
    let norm = |s: &str| s.to_ascii_uppercase().replace(['-', ' '], "");
    let want = norm(product);
    let matches = |p: &&Value| {
        let named = p["name"].as_str().map(norm) == Some(want.clone());
        named || p["id"].as_str().map(norm) == Some(want.clone())
    };
    let p = products
        .iter()
        .map(|p| p.get("product").unwrap_or(p))
        .find(matches)?;
    let net = p["price"]["net"].as_str().or_else(|| p["price"].as_str())?;
    euros_to_cents(net)
}

/// `104.00` as cents.
fn euros_to_cents(s: &str) -> Option<Cents> {
    let v: f64 = s.trim().parse().ok()?;
    Some((v * 100.0).round() as Cents)
}

/// The costs of `cfg` and the Hetzner servers (`Err`: why the APIs could not be asked).
pub fn costs_doc(cfg: &FinanceConfig, hetzner: Result<Vec<CostLine>, String>) -> CostsDoc {
    let mut items: Vec<CostLine> = Vec::new();
    let hetzner_error = match hetzner {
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
        hetzner_error,
        config_path: config_path().display().to_string(),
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

/// The projection of `cfg.project` with `o` applied, against `monthly_costs` (servers and items)
/// and the configured compliance and per-TB costs (TAX-PLAN.md §14, §15).
pub fn project_doc(
    cfg: &FinanceConfig,
    o: &ProjectOverrides,
    monthly_costs: Cents,
    journal_vat: Option<u32>,
) -> ProjectDoc {
    let p = &cfg.project;
    let tiers: Vec<TierPlan> = azlin_token::tiers::TIERS
        .iter()
        .map(|t| TierPlan {
            id: t.id.to_string(),
            month_cents: t.cents_month,
            year_cents: t.cents_year,
            quota_tb: t.quota_bytes as f64 / 1e12,
            share: p.mix.get(t.id).copied().unwrap_or(0.0),
        })
        .collect();
    let route = |name: &str, fallback: Route| Route::parse(name).unwrap_or(fallback);
    let vat_permille = o.vat_permille.or(p.vat_permille).or(journal_vat).unwrap_or(200);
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
         Paddle, Polar or Creem: their fees instead of ours and no compliance cost (TAX-PLAN.md \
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

#[cfg(test)]
#[path = "finance_tests.rs"]
mod tests;
