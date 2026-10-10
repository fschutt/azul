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

use crate::forms::{Field, Forms};
use crate::pages::{Fetch, Filters};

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
    let _ = (command, read::<SummaryDoc>(v));
    Err("not built yet".to_string())
}

// ==== the page's fetches ====

/// The tabs.
pub const TABS: [&str; 4] = ["Overview", "Returns", "Evidence", "Projection"];

/// The month and the quarter the Returns tab opens on at `now` (unix seconds): the last ones
/// that have ended, the ones whose returns are due next.
#[must_use]
pub fn default_periods(now: i64) -> (String, String) {
    let _ = now;
    (String::new(), String::new())
}

/// What the Finance page fetches on its tab `f.finance_tab`.
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    let _ = f;
    Vec::new()
}

/// `finance project`'s flags from the Projection tab's fields (per cent where azctl takes per
/// cent).
///
/// # Errors
/// A field that is not a number, or out of range.
pub fn project_args(forms: &Forms) -> Result<Vec<String>, String> {
    let _ = (forms, Field::ProjMonths);
    Ok(Vec::new())
}

/// The first and last day of a month (`2026-10`) or a quarter (`2026-Q4`), for `finance datev`.
#[must_use]
pub fn period_bounds(period: &str) -> Option<(String, String)> {
    let _ = period;
    None
}

/// Where the Returns tab writes its files: `<home>/Documents/Azlin/finance`.
#[must_use]
pub fn export_dir(home: &Path) -> PathBuf {
    home.to_path_buf()
}

/// `finance oss <quarter> --csv <file>`: the file in [`export_dir`] (created if need be).
///
/// # Errors
/// No home directory, or the directory could not be made.
pub fn csv_args(quarter: &str) -> Result<Vec<String>, String> {
    let _ = quarter;
    Err("not built yet".to_string())
}

/// `finance datev --from --to --out <file>` for the quarter.
///
/// # Errors
/// Not a quarter, no home directory, or the directory could not be made.
pub fn datev_args(quarter: &str) -> Result<Vec<String>, String> {
    let _ = quarter;
    Err("not built yet".to_string())
}

// ==== the view ====

/// The Finance page's body.
#[must_use]
pub fn view(s: &crate::AzCtl, app: &azul::prelude::RefAny) -> azul::prelude::Dom {
    let _ = (s, app);
    azul::prelude::Dom::create_div()
}

#[cfg(test)]
#[path = "tests/finance_tests.rs"]
mod tests;
