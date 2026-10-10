//! The Finance page (iso/docs/TAX-PLAN.md §15): Azlin's own VAT, from `azctl --json finance ...`
//! (iso/docs/AZCTL-JSON.md). Four tabs:
//!
//! - **Overview:** revenue, net and VAT this year, by country; the EUR 10,000 and EUR 100,000
//!   thresholds; buyers outside the EU against theirs; the next deadlines with their amounts and
//!   what the operator does by hand.
//! - **Returns:** a month's UStVA (the Kennzahlen to type into Mein ELSTER) and a quarter's OSS
//!   return (its lines, corrections and total); "Write the BZSt CSV", "Export for the tax advisor
//!   (DATEV)", "Record as filed" (planned and confirmed like every action), "Post the journal".
//! - **Evidence:** the sales whose country evidence needs a look, the conflicts, the sales in
//!   blocked countries, and whether the journal's hash chain verifies.
//! - **Projection:** revenue against costs over the months ahead with adjustable assumptions, and
//!   the same months through a merchant of record.
//!
//! azctl computes everything; AzCtl renders it and never files anything (TAX-PLAN.md §10). The
//! documents' structs take missing fields as defaults and ignore unknown ones, like `model`'s.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use azul::prelude::*;

use crate::forms::{Field, Forms};
use crate::pages::{Fetch, Filters};
use crate::ui::{
    badge, big, button, card, card_row, facts, field, form_row, meter, para, primary, quiet,
    segmented, table, text, vcol, Row, Tone,
};
use crate::view::{pending, slot};
use crate::{format, ids, look, model::Body, Act, AzCtl, Seg};

// ==== the documents ====

/// `finance summary`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SummaryDoc {
    pub year: i64,
    pub from: String,
    pub to: String,
    pub oss_since: Option<String>,
    pub months: Vec<MonthSum>,
    pub countries: Vec<CountrySum>,
    pub gross_cents: i64,
    pub net_cents: i64,
    pub vat_cents: i64,
    pub sales: i64,
    pub reversals: i64,
    pub review: i64,
    pub conflicts: i64,
    pub thresholds: Vec<Threshold>,
    pub foreign: Vec<Foreign>,
    pub deadlines: Vec<Deadline>,
    pub journal_entries: i64,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MonthSum {
    pub month: String,
    pub gross_cents: i64,
    pub net_cents: i64,
    pub vat_cents: i64,
    pub sales: i64,
    pub reversals: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CountrySum {
    pub country: String,
    /// `domestic` | `oss` | `non_eu` | `reverse_charge`.
    pub scheme: String,
    pub gross_cents: i64,
    pub net_cents: i64,
    pub vat_cents: i64,
    pub sales: i64,
    pub reversals: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Threshold {
    /// `eu_10000` | `one_item_100000`.
    pub name: String,
    pub limit_cents: i64,
    pub previous_cents: i64,
    pub current_cents: i64,
    pub share: f64,
    pub exceeded: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Foreign {
    pub country: String,
    /// `sell` | `block`.
    pub policy: String,
    pub counted_cents: i64,
    pub approx_limit_cents: Option<i64>,
    pub share: f64,
    /// `ok` | `watch` | `act` | `over`.
    pub level: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Deadline {
    /// `ustva` | `oss` | `zm` | `annual_vat`.
    pub filing: String,
    pub period: String,
    pub due: String,
    pub due_at: i64,
    pub days_left: i64,
    pub moved: bool,
    pub note: String,
    pub amount_cents: Option<i64>,
    pub filed: bool,
}

/// `finance deadlines`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DeadlinesDoc {
    pub today: String,
    pub deadlines: Vec<Deadline>,
    pub notes: Vec<String>,
}

/// A return recorded as filed.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Filed {
    pub id: i64,
    pub return_kind: String,
    pub period: String,
    pub filed_day: String,
    pub reference: Option<String>,
    pub paid_day: Option<String>,
}

/// One Kennzahl.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct KzLine {
    pub kz: String,
    pub label: String,
    pub value: String,
    pub cents: i64,
}

/// `finance ustva`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct UstvaDoc {
    pub period: String,
    pub lines: Vec<KzLine>,
    pub due: String,
    pub moved: bool,
    pub filed: Option<Filed>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OssLine {
    pub country: String,
    pub rate_permille: i64,
    pub gross_cents: i64,
    pub net_cents: i64,
    pub vat_cents: i64,
    pub booked_vat_cents: i64,
    pub entries: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OssCorrection {
    pub country: String,
    pub period: String,
    pub delta_vat_cents: i64,
    pub declared_before_cents: Option<i64>,
    pub corrected_cents: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OssReturn {
    pub quarter: String,
    pub lines: Vec<OssLine>,
    pub corrections: Vec<OssCorrection>,
    pub total_vat_cents: i64,
    pub nil: bool,
}

/// `finance oss`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OssDoc {
    pub quarter: String,
    #[serde(rename = "return")]
    pub ret: OssReturn,
    pub csv: Option<String>,
    pub csv_error: Option<String>,
    pub csv_path: Option<String>,
    pub due: String,
    pub filed: Option<Filed>,
    pub notes: Vec<String>,
}

/// `finance datev`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DatevDoc {
    pub from: String,
    pub to: String,
    pub file: String,
    pub entries: i64,
    pub bytes: i64,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

/// A journal entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EntryRow {
    pub seq: i64,
    pub day: String,
    pub kind: String,
    pub checkout_id: String,
    pub country: String,
    pub scheme: String,
    pub rate_permille: i64,
    pub gross_cents: i64,
    pub net_cents: i64,
    pub vat_cents: i64,
    pub evidence: String,
    pub rule: String,
    pub conflict: bool,
    pub service: String,
}

/// `finance evidence`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EvidenceDoc {
    pub days: i64,
    pub from: String,
    pub sales: i64,
    pub review: Vec<EntryRow>,
    pub conflicts: Vec<EntryRow>,
    pub blocked: Vec<EntryRow>,
    pub rules: BTreeMap<String, i64>,
    pub notes: Vec<String>,
}

/// `finance journal`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct JournalDoc {
    pub entries: Vec<EntryRow>,
    pub total: i64,
    pub verified: bool,
    pub error: Option<String>,
}

/// One cost.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CostLine {
    pub name: String,
    pub source: String,
    pub monthly_cents: i64,
    pub note: Option<String>,
}

/// `finance costs`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CostsDoc {
    pub items: Vec<CostLine>,
    pub monthly_cents: i64,
    pub per_tb_month_cents: i64,
    pub compliance_yearly_cents: i64,
    pub hetzner_error: Option<String>,
    pub config_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Assumptions {
    pub months: i64,
    pub start_subscribers: f64,
    pub new_per_month: f64,
    pub growth: f64,
    pub churn: f64,
    pub yearly_share: f64,
    pub vat_permille: i64,
    pub fill: f64,
    pub route_monthly: String,
    pub route_yearly: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MonthRow {
    pub month: i64,
    pub subscribers: f64,
    pub payments: f64,
    pub gross_cents: i64,
    pub vat_cents: i64,
    pub fees_cents: i64,
    pub revenue_cents: i64,
    pub costs_cents: i64,
    pub margin_cents: i64,
    pub stored_tb: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MorRow {
    pub route: String,
    pub fees_cents: i64,
    pub margin_cents: i64,
    pub ours_minus_mor_cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Projection {
    pub rows: Vec<MonthRow>,
    pub gross_cents: i64,
    pub vat_cents: i64,
    pub fees_cents: i64,
    pub revenue_cents: i64,
    pub costs_cents: i64,
    pub margin_cents: i64,
    pub first_positive_month: Option<i64>,
    pub mor: Vec<MorRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BreakEven {
    pub tier: String,
    pub period: String,
    pub price_cents: i64,
    pub mor: String,
    pub monthly_cents: Option<i64>,
}

/// `finance project`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProjectDoc {
    pub assumptions: Assumptions,
    pub projection: Projection,
    pub break_even: Vec<BreakEven>,
    pub notes: Vec<String>,
}

/// A finance document, by its command.
#[derive(Debug, Clone, PartialEq)]
pub enum FinanceBody {
    Summary(SummaryDoc),
    Deadlines(DeadlinesDoc),
    Ustva(UstvaDoc),
    Oss(OssDoc),
    Datev(DatevDoc),
    Evidence(EvidenceDoc),
    Journal(JournalDoc),
    Costs(CostsDoc),
    Project(ProjectDoc),
}

/// The finance commands AzCtl reads (the actions are action documents).
pub const COMMANDS: [&str; 9] = [
    "finance summary",
    "finance deadlines",
    "finance ustva",
    "finance oss",
    "finance datev",
    "finance evidence",
    "finance journal",
    "finance costs",
    "finance project",
];

/// Whether `command` is one of [`COMMANDS`].
#[must_use]
pub fn handles(command: &str) -> bool {
    COMMANDS.contains(&command)
}

fn read<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// The body of a document of `command` (one of [`COMMANDS`]).
///
/// # Errors
/// The document does not have the command's shape, or the command is not a finance read.
pub fn read_body(command: &str, v: Value) -> Result<FinanceBody, String> {
    Ok(match command {
        "finance summary" => FinanceBody::Summary(read(v)?),
        "finance deadlines" => FinanceBody::Deadlines(read(v)?),
        "finance ustva" => FinanceBody::Ustva(read(v)?),
        "finance oss" => FinanceBody::Oss(read(v)?),
        "finance datev" => FinanceBody::Datev(read(v)?),
        "finance evidence" => FinanceBody::Evidence(read(v)?),
        "finance journal" => FinanceBody::Journal(read(v)?),
        "finance costs" => FinanceBody::Costs(read(v)?),
        "finance project" => FinanceBody::Project(read(v)?),
        other => return Err(format!("{other} is no finance read")),
    })
}

// ==== the page's fetches ====

/// The tabs.
pub const TABS: [&str; 4] = ["Overview", "Returns", "Evidence", "Projection"];

/// The month and the quarter the Returns tab opens on at `now` (unix seconds): the last ones
/// that have ended, the ones whose returns are due next.
#[must_use]
pub fn default_periods(now: i64) -> (String, String) {
    let (y, m, _) = format::civil_from_days(now.div_euclid(86_400));
    let (month_year, month) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let q = (m - 1) / 3 + 1;
    let (quarter_year, quarter) = if q == 1 { (y - 1, 4) } else { (y, q - 1) };
    (
        format!("{month_year:04}-{month:02}"),
        format!("{quarter_year:04}-Q{quarter}"),
    )
}

/// What the Finance page fetches on its tab `f.finance_tab`.
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    match f.finance_tab {
        1 => vec![
            Fetch::new("finance-ustva", &["finance", "ustva", f.finance_month.as_str()]),
            Fetch::new("finance-oss", &["finance", "oss", f.finance_quarter.as_str()]),
        ],
        2 => vec![
            Fetch::new("finance-evidence", &["finance", "evidence"]),
            Fetch::new("finance-journal", &["finance", "journal"]),
        ],
        3 => {
            let mut args = vec!["finance", "project"];
            args.extend(f.finance_project.iter().map(String::as_str));
            vec![
                Fetch::new("finance-project", &args),
                Fetch::new("finance-costs", &["finance", "costs"]),
            ]
        }
        _ => vec![
            Fetch::new("finance-summary", &["finance", "summary"]),
            Fetch::new("finance-deadlines", &["finance", "deadlines"]),
        ],
    }
}

/// `finance project`'s flags from the Projection tab's fields (per cent where azctl takes per
/// cent).
///
/// # Errors
/// A field that is not a number, or out of range.
pub fn project_args(forms: &Forms) -> Result<Vec<String>, String> {
    let number = |field: Field, what: &str, max: f64| -> Result<String, String> {
        let raw = forms.get(field).trim().replace(',', ".");
        let v: f64 = raw
            .parse()
            .map_err(|_| format!("{what}: {raw:?} is not a number"))?;
        if !(0.0..=max).contains(&v) {
            return Err(format!("{what} is between 0 and {max}"));
        }
        Ok(raw)
    };
    let months = number(Field::ProjMonths, "the months", 120.0)?;
    if months.parse::<u32>().map_or(true, |m| m == 0) {
        return Err("the months are a whole number from 1 to 120".to_string());
    }
    let pairs = [
        ("--months", months),
        ("--new", number(Field::ProjNew, "new subscribers a month", 1e7)?),
        ("--growth", number(Field::ProjGrowth, "the growth (%)", 100.0)?),
        ("--churn", number(Field::ProjChurn, "the churn (%)", 100.0)?),
        ("--yearly", number(Field::ProjYearly, "the yearly share (%)", 100.0)?),
        ("--fill", number(Field::ProjFill, "the fill (%)", 100.0)?),
    ];
    Ok(pairs
        .into_iter()
        .flat_map(|(flag, value)| [flag.to_string(), value])
        .collect())
}

/// The first and last day of a month (`2026-10`) or a quarter (`2026-Q4`), for `finance datev`.
#[must_use]
pub fn period_bounds(period: &str) -> Option<(String, String)> {
    let (year, rest) = period.trim().split_once('-')?;
    if year.len() != 4 {
        return None;
    }
    let y: i64 = year.parse().ok()?;
    let (first, last) = if let Some(q) = rest.strip_prefix('Q') {
        let q: u32 = q.parse().ok()?;
        if !(1..=4).contains(&q) {
            return None;
        }
        ((q - 1) * 3 + 1, q * 3)
    } else {
        let m: u32 = rest.parse().ok()?;
        if !(1..=12).contains(&m) {
            return None;
        }
        (m, m)
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match last {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    Some((
        format!("{y:04}-{first:02}-01"),
        format!("{y:04}-{last:02}-{days:02}"),
    ))
}

/// Where the Returns tab writes its files: `<home>/Documents/Azlin/finance`.
#[must_use]
pub fn export_dir(home: &Path) -> PathBuf {
    home.join("Documents").join("Azlin").join("finance")
}

/// A file of [`export_dir`] under the user's home, the directory made if need be.
fn export_file(name: &str) -> Result<String, String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("no home directory to write the export to")?;
    let dir = export_dir(Path::new(&home));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir.join(name).display().to_string())
}

/// `finance oss <quarter> --csv <file>`: the file in [`export_dir`] (created if need be).
///
/// # Errors
/// No home directory, or the directory could not be made.
pub fn csv_args(quarter: &str) -> Result<Vec<String>, String> {
    let q = quarter.trim();
    if !q.contains('Q') || period_bounds(q).is_none() {
        return Err(format!("{q:?} is no quarter (YYYY-Qn)"));
    }
    let file = export_file(&format!("oss-{q}.csv"))?;
    Ok(["finance", "oss", q, "--csv", file.as_str()]
        .iter()
        .map(|a| (*a).to_string())
        .collect())
}

/// `finance datev --from --to --out <file>` for the quarter.
///
/// # Errors
/// Not a quarter, no home directory, or the directory could not be made.
pub fn datev_args(quarter: &str) -> Result<Vec<String>, String> {
    let q = quarter.trim();
    let (from, to) = period_bounds(q).ok_or_else(|| format!("{q:?} is no period"))?;
    let file = export_file(&format!("datev-{q}.csv"))?;
    let args = ["finance", "datev", "--from", &from, "--to", &to, "--out", &file];
    Ok(args.iter().map(|a| (*a).to_string()).collect())
}

// ==== the view ====

/// The Finance page's body: the tabs, then the chosen tab.
#[must_use]
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    let tab = s.filters.finance_tab;
    col.add_child(form_row(vec![segmented(
        &TABS,
        tab,
        ids::FINANCE_TAB,
        app,
        Seg::FinanceTab,
    )]));
    match tab {
        1 => returns(&mut col, s, app),
        2 => evidence(&mut col, s, app),
        3 => projection(&mut col, s, app),
        _ => overview(&mut col, s, app),
    }
    col.add_child(quiet(
        "azctl computes and prepares; you file in Mein ELSTER and the BZSt portal and pay. Not \
         legal or tax advice: TAX-PLAN.md §16 lists what the tax advisor must confirm.",
    ));
    col
}

/// The finance document in slot `key` (and its error banner over `col`).
fn finance_doc<'a>(s: &'a AzCtl, key: &str, what: &str, col: &mut Dom) -> Option<&'a FinanceBody> {
    match slot(s, key, what, col).map(|d| &d.body) {
        Some(Body::Finance(b)) => Some(b.as_ref()),
        _ => None,
    }
}

fn scheme_words(scheme: &str) -> &'static str {
    match scheme {
        "domestic" => "German VAT",
        "oss" => "OSS",
        "non_eu" => "outside the EU",
        "reverse_charge" => "reverse charge",
        _ => "?",
    }
}

fn rate(permille: i64) -> String {
    format!("{}.{} %", permille / 10, permille % 10)
}

fn deadline_badge(d: &Deadline) -> Dom {
    if d.filed {
        badge("filed", Tone::Ok)
    } else if d.days_left <= 3 {
        badge(format!("{} days", d.days_left), Tone::Bad)
    } else if d.days_left <= 14 {
        badge(format!("{} days", d.days_left), Tone::Warn)
    } else {
        badge(format!("{} days", d.days_left), Tone::Muted)
    }
}

fn filing_words(filing: &str) -> &'static str {
    match filing {
        "ustva" => "UStVA",
        "oss" => "OSS return",
        "zm" => "ZM",
        "annual_vat" => "annual VAT return",
        _ => "?",
    }
}

fn deadline_rows(deadlines: &[Deadline]) -> Vec<Row> {
    deadlines
        .iter()
        .map(|d| Row {
            label: format!("{} {} due {}", filing_words(&d.filing), d.period, d.due),
            cells: vec![
                text(d.due.clone()),
                text(filing_words(&d.filing)),
                text(d.period.clone()),
                text(d.amount_cents.map_or_else(|| "-".to_string(), format::eur)),
                deadline_badge(d),
                para(d.note.clone(), look::QUIET),
            ],
            pick: None,
            picked: false,
        })
        .collect()
}

const DEADLINE_COLS: [(&str, f32); 6] = [
    ("Due", 11.0),
    ("Return", 13.0),
    ("Period", 9.0),
    ("Amount", 11.0),
    ("", 9.0),
    ("What you do", 47.0),
];

// ---- Overview ----

fn overview(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut year = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_YEAR));
    match finance_doc(s, "finance-summary", "the year's figures", &mut year) {
        Some(FinanceBody::Summary(d)) => summary(&mut year, d, app),
        _ => year.add_child(pending(s, "finance-summary", "figures")),
    }
    col.add_child(year);
    let mut due = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_DEADLINES));
    match finance_doc(s, "finance-deadlines", "the deadlines", &mut due) {
        Some(FinanceBody::Deadlines(d)) => {
            let rows = deadline_rows(&d.deadlines);
            due.add_child(table("fin-deadlines-table", &DEADLINE_COLS, rows, app));
            for n in &d.notes {
                due.add_child(quiet(n.clone()));
            }
        }
        _ => due.add_child(pending(s, "finance-deadlines", "deadlines")),
    }
    col.add_child(card("Deadlines", due));
}

fn summary(col: &mut Dom, d: &SummaryDoc, app: &RefAny) {
    let net = format!("net {}", format::eur(d.net_cents));
    col.add_child(card_row(vec![
        big(&format!("Gross {}", d.year), format::eur(d.gross_cents), net),
        big("VAT inside it", format::eur(d.vat_cents), format!("{} sale(s)", d.sales)),
        big(
            "Reversals",
            d.reversals.to_string(),
            format!("{} for review, {} conflict(s)", d.review, d.conflicts),
        ),
    ]));
    col.add_child(facts(vec![
        ("Period", format!("{} - {}", d.from, d.to)),
        (
            "OSS since",
            d.oss_since
                .clone()
                .unwrap_or_else(|| "not registered: the EUR 10,000 threshold applies".into()),
        ),
        ("Journal", format!("{} entries", d.journal_entries)),
    ]));
    let mut thresholds = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_THRESHOLDS));
    for t in &d.thresholds {
        let name = match t.name.as_str() {
            "eu_10000" => "EUR 10,000: EU consumers taxed in Germany below it",
            "one_item_100000" => "EUR 100,000: one piece of evidence suffices below it",
            other => other,
        };
        let tone = if t.exceeded { Tone::Warn } else { Tone::Ok };
        thresholds.add_child(para(name.to_string(), look::QUIET));
        thresholds.add_child(meter(t.share, &[0.5, 0.8], tone, name));
        thresholds.add_child(quiet(format!(
            "{} of {} this year, {} last year{}",
            format::eur(t.current_cents),
            format::eur(t.limit_cents),
            format::eur(t.previous_cents),
            if t.exceeded { ": exceeded" } else { "" }
        )));
    }
    col.add_child(card("Thresholds", thresholds));
    let rows = d
        .countries
        .iter()
        .map(|c| {
            Row::texts(vec![
                c.country.clone(),
                scheme_words(&c.scheme).to_string(),
                format::eur(c.gross_cents),
                format::eur(c.net_cents),
                format::eur(c.vat_cents),
                format!("{} / {}", c.sales, c.reversals),
            ])
        })
        .collect();
    let cols = [
        ("Country", 12.0),
        ("Taxed", 20.0),
        ("Gross", 17.0),
        ("Net", 17.0),
        ("VAT", 17.0),
        ("Sales / reversals", 17.0),
    ];
    let mut by_country = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_COUNTRIES));
    by_country.add_child(table("fin-countries-table", &cols, rows, app));
    col.add_child(card("By country", by_country));
    if !d.foreign.is_empty() {
        let rows = d
            .foreign
            .iter()
            .map(|f| Row {
                label: format!("{} {} {}", f.country, f.policy, f.level),
                cells: vec![
                    text(f.country.clone()),
                    text(f.policy.clone()),
                    match f.level.as_str() {
                        "over" => badge("over", Tone::Bad),
                        "act" => badge("act now", Tone::Bad),
                        "watch" => badge("watch", Tone::Warn),
                        _ => badge("ok", Tone::Ok),
                    },
                    text(format::percent(f.share)),
                ],
                pick: None,
                picked: false,
            })
            .collect();
        let cols = [("Country", 20.0), ("At checkout", 25.0), ("", 25.0), ("Of its threshold", 30.0)];
        let mut foreign = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_FOREIGN));
        foreign.add_child(table("fin-foreign-table", &cols, rows, app));
        foreign.add_child(quiet(
            "Outside the EU each country's own threshold counts (TAX-PLAN.md §8): at \"act now\" \
             block it, register, or route it to a merchant of record.",
        ));
        col.add_child(card("Outside the EU", foreign));
    }
    for n in &d.notes {
        col.add_child(quiet(n.clone()));
    }
}

// ---- Returns ----

fn returns(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field("UStVA month", Field::FinanceMonth, s, app, ids::FIN_MONTH, "2026-09", 110.0),
        field("OSS quarter", Field::FinanceQuarter, s, app, ids::FIN_QUARTER, "2026-Q3", 110.0),
        primary("Show", ids::FIN_APPLY, app, Act::FinanceApply),
        button("Post the journal now", ids::FIN_POST, app, Act::PlanFinancePost),
    ]));
    let mut ustva = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_USTVA));
    let mut title = format!("UStVA {}", s.filters.finance_month);
    match finance_doc(s, "finance-ustva", "the UStVA", &mut ustva) {
        Some(FinanceBody::Ustva(u)) => {
            title = format!("UStVA {} (due {}{})", u.period, u.due, if u.moved { ", moved" } else { "" });
            let rows = u
                .lines
                .iter()
                .map(|l| Row::texts(vec![format!("Kz {}", l.kz), l.value.clone(), l.label.clone()]))
                .collect();
            let cols = [("Kennzahl", 16.0), ("Value", 16.0), ("", 68.0)];
            ustva.add_child(table("fin-ustva-table", &cols, rows, app));
            if let Some(f) = &u.filed {
                let reference = f.reference.clone().unwrap_or_else(|| "-".into());
                ustva.add_child(badge(format!("filed {} ({reference})", f.filed_day), Tone::Ok));
            }
            for n in &u.notes {
                ustva.add_child(quiet(n.clone()));
            }
            ustva.add_child(button("Record the UStVA as filed", ids::FIN_FILED_USTVA, app, Act::PlanFiledUstva));
        }
        _ => ustva.add_child(pending(s, "finance-ustva", "UStVA")),
    }
    col.add_child(card(&title, ustva));
    let mut oss = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_OSS));
    let mut title = format!("OSS return {}", s.filters.finance_quarter);
    match finance_doc(s, "finance-oss", "the OSS return", &mut oss) {
        Some(FinanceBody::Oss(o)) => {
            title = format!("OSS return {} (due {}, never moved)", o.quarter, o.due);
            oss_body(&mut oss, o, app);
        }
        _ => oss.add_child(pending(s, "finance-oss", "OSS return")),
    }
    oss.add_child(form_row(vec![
        field("Reference (BZSt / ELSTER)", Field::FinanceReference, s, app, ids::FIN_REFERENCE, "the return's reference number", 220.0),
        button("Write the BZSt CSV", ids::FIN_CSV, app, Act::FinanceCsv),
        button("Export for the tax advisor (DATEV)", ids::FIN_DATEV, app, Act::FinanceDatev),
        button("Record the OSS return as filed", ids::FIN_FILED_OSS, app, Act::PlanFiledOss),
    ]));
    if let Some(FinanceBody::Datev(d)) = finance_doc(s, "finance-datev", "the DATEV export", &mut oss) {
        oss.add_child(badge(format!("DATEV batch: {} bookings in {}", d.entries, d.file), Tone::Ok));
        for w in &d.warnings {
            oss.add_child(badge(w.clone(), Tone::Warn));
        }
    }
    col.add_child(card(&title, oss));
}

fn oss_body(col: &mut Dom, o: &OssDoc, app: &RefAny) {
    let r = &o.ret;
    col.add_child(big(
        "To pay to the Bundeskasse",
        format::eur(r.total_vat_cents),
        if r.nil { "a nil return".into() } else { format!("{} line(s)", r.lines.len()) },
    ));
    let rows = r
        .lines
        .iter()
        .map(|l| {
            Row::texts(vec![
                l.country.clone(),
                rate(l.rate_permille),
                format::eur(l.net_cents),
                format::eur(l.vat_cents),
                l.entries.to_string(),
            ])
        })
        .collect();
    let cols = [("Member state", 20.0), ("Rate", 15.0), ("Net", 25.0), ("VAT", 25.0), ("Entries", 15.0)];
    col.add_child(table("fin-oss-table", &cols, rows, app));
    if !r.corrections.is_empty() {
        let rows = r
            .corrections
            .iter()
            .map(|c| {
                Row::texts(vec![
                    c.country.clone(),
                    c.period.clone(),
                    format::eur(c.delta_vat_cents),
                    c.corrected_cents.map_or_else(|| "needs the filed figures".into(), format::eur),
                ])
            })
            .collect();
        let cols = [("Member state", 20.0), ("Corrects", 20.0), ("Change", 25.0), ("VAT now", 35.0)];
        col.add_child(para("Corrections of earlier quarters".to_string(), look::QUIET));
        col.add_child(table("fin-oss-corrections", &cols, rows, app));
    }
    match (&o.csv_path, &o.csv_error) {
        (Some(p), _) => col.add_child(badge(format!("CSV written: {p}"), Tone::Ok)),
        (None, Some(e)) => col.add_child(badge(format!("No CSV: {e}"), Tone::Bad)),
        (None, None) => {}
    }
    for n in &o.notes {
        col.add_child(quiet(n.clone()));
    }
}

// ---- Evidence ----

fn entry_rows(entries: &[EntryRow]) -> Vec<Row> {
    entries
        .iter()
        .map(|e| {
            Row::texts(vec![
                format!("#{}", e.seq),
                e.day.clone(),
                e.evidence.clone(),
                e.rule.replace('_', " "),
                format!("{} ({})", e.country, scheme_words(&e.scheme)),
                format::eur(e.gross_cents),
            ])
        })
        .collect()
}

const ENTRY_COLS: [(&str, f32); 6] = [
    ("Entry", 9.0),
    ("Day", 14.0),
    ("Evidence", 16.0),
    ("Rule", 19.0),
    ("Booked as", 26.0),
    ("Gross", 16.0),
];

fn evidence(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut ev = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_EVIDENCE));
    match finance_doc(s, "finance-evidence", "the evidence", &mut ev) {
        Some(FinanceBody::Evidence(d)) => {
            let rules: Vec<String> = d.rules.iter().map(|(k, n)| format!("{} {n}", k.replace('_', " "))).collect();
            ev.add_child(facts(vec![
                ("Since", d.from.clone()),
                ("Sales", d.sales.to_string()),
                ("Resolved by", rules.join(", ")),
            ]));
            let lists = [
                ("For review (the advisor's periodic check)", &d.review, "fin-review"),
                ("Conflicts (an item names another country)", &d.conflicts, "fin-conflicts"),
                ("In blocked countries (refund at the provider)", &d.blocked, "fin-blocked"),
            ];
            for (what, rows, id) in lists {
                ev.add_child(para(format!("{what}: {}", rows.len()), look::QUIET));
                if !rows.is_empty() {
                    ev.add_child(table(id, &ENTRY_COLS, entry_rows(rows), app));
                }
            }
            for n in &d.notes {
                ev.add_child(quiet(n.clone()));
            }
        }
        _ => ev.add_child(pending(s, "finance-evidence", "evidence")),
    }
    col.add_child(card("Country evidence", ev));
    let mut journal = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_JOURNAL));
    match finance_doc(s, "finance-journal", "the journal", &mut journal) {
        Some(FinanceBody::Journal(j)) => {
            let verdict = match (&j.error, j.verified) {
                (Some(e), _) => badge(format!("the chain is broken: {e}"), Tone::Bad),
                (None, true) => badge(format!("all {} entries verify", j.total), Tone::Ok),
                (None, false) => badge("not verified", Tone::Warn),
            };
            journal.add_child(verdict);
            journal.add_child(quiet(
                "Append-only and hash-chained (GoBD, TAX-PLAN.md §11): an entry is never changed; a \
                 correction is a new entry.",
            ));
        }
        _ => journal.add_child(pending(s, "finance-journal", "journal check")),
    }
    col.add_child(card("Journal", journal));
}

// ---- Projection ----

fn projection(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field("Months", Field::ProjMonths, s, app, ids::PROJ_MONTHS, "24", 70.0),
        field("New a month", Field::ProjNew, s, app, ids::PROJ_NEW, "50", 90.0),
        field("Growth %", Field::ProjGrowth, s, app, ids::PROJ_GROWTH, "5", 70.0),
        field("Churn %", Field::ProjChurn, s, app, ids::PROJ_CHURN, "2", 70.0),
        field("Yearly %", Field::ProjYearly, s, app, ids::PROJ_YEARLY, "40", 70.0),
        field("Fill %", Field::ProjFill, s, app, ids::PROJ_FILL, "30", 70.0),
        primary("Apply", ids::FIN_APPLY, app, Act::FinanceApply),
    ]));
    col.add_child(quiet(
        "Fill: the share of the quotas in use, in stored bytes - what the quota counts (D28) and what the \
         fleet stores; what compression saves is the customer's, so the costs add no compression ratio.",
    ));
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_PROJECT));
    match finance_doc(s, "finance-project", "the projection", &mut body) {
        Some(FinanceBody::Project(p)) => project_body(&mut body, p, app),
        _ => body.add_child(pending(s, "finance-project", "projection")),
    }
    col.add_child(card("Revenue against costs", body));
    let mut costs = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_COSTS));
    match finance_doc(s, "finance-costs", "the costs", &mut costs) {
        Some(FinanceBody::Costs(c)) => {
            let rows = c
                .items
                .iter()
                .map(|i| {
                    Row::texts(vec![
                        i.name.clone(),
                        i.source.clone(),
                        format::eur(i.monthly_cents),
                        i.note.clone().unwrap_or_default(),
                    ])
                })
                .collect();
            let cols = [("Cost", 34.0), ("From", 20.0), ("A month", 16.0), ("", 30.0)];
            costs.add_child(table("fin-costs-table", &cols, rows, app));
            costs.add_child(facts(vec![
                ("A month", format::eur(c.monthly_cents)),
                ("Per stored TB beyond it", format::eur(c.per_tb_month_cents)),
                ("Doing the VAT ourselves, a year", format::eur(c.compliance_yearly_cents)),
                ("Edit in", c.config_path.clone()),
            ]));
            if let Some(e) = &c.hetzner_error {
                costs.add_child(badge(format!("Hetzner not read: {e}"), Tone::Warn));
            }
        }
        _ => costs.add_child(pending(s, "finance-costs", "costs")),
    }
    col.add_child(card("Costs", costs));
}

fn project_body(col: &mut Dom, p: &ProjectDoc, app: &RefAny) {
    let pr = &p.projection;
    let first = pr
        .first_positive_month
        .map_or_else(|| "not within the months".to_string(), |m| format!("month {m}"));
    col.add_child(card_row(vec![
        big(&format!("Margin over {} months", pr.rows.len()), format::eur(pr.margin_cents), first),
        big("Gross", format::eur(pr.gross_cents), format!("VAT {}", format::eur(pr.vat_cents))),
        big("Fees", format::eur(pr.fees_cents), format!("costs {}", format::eur(pr.costs_cents))),
    ]));
    let rows = pr
        .rows
        .iter()
        .map(|r| {
            Row::texts(vec![
                r.month.to_string(),
                format!("{:.0}", r.subscribers),
                format::eur(r.gross_cents),
                format::eur(r.vat_cents),
                format::eur(r.fees_cents),
                format::eur(r.costs_cents),
                format::eur(r.margin_cents),
            ])
        })
        .collect();
    let cols = [
        ("Month", 8.0),
        ("Subscribers", 12.0),
        ("Gross", 16.0),
        ("VAT", 16.0),
        ("Fees", 14.0),
        ("Costs", 16.0),
        ("Margin", 18.0),
    ];
    col.add_child(table("fin-project-table", &cols, rows, app));
    let rows = pr
        .mor
        .iter()
        .map(|m| {
            Row::texts(vec![
                m.route.replace('_', " "),
                format::eur(m.fees_cents),
                format::eur(m.margin_cents),
                format::eur(m.ours_minus_mor_cents),
            ])
        })
        .collect();
    let cols = [("Merchant of record", 34.0), ("Its fees", 22.0), ("Margin", 22.0), ("Ours more by", 22.0)];
    let mut mor = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_MOR));
    mor.add_child(para("The same months through a merchant of record (TAX-PLAN.md §14)".to_string(), look::QUIET));
    mor.add_child(table("fin-mor-table", &cols, rows, app));
    col.add_child(mor);
    for n in &p.notes {
        col.add_child(quiet(n.clone()));
    }
}

#[cfg(test)]
#[path = "tests/finance_tests.rs"]
mod tests;
