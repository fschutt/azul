//! The Finance page: Azlin's own VAT and the UG's books, from `azctl --json finance ...` (the
//! JSON contract). Seven tabs:
//!
//! - **Overview:** revenue, net and VAT this year, by country; the EUR 10,000 and EUR 100,000
//!   thresholds; buyers outside the EU against theirs; the next deadlines with their amounts and
//!   what the operator does by hand.
//! - **Returns:** a month's UStVA (the Kennzahlen, the dry run's checks, "Write the UStVA XML" for
//!   Mein ELSTER's upload) and a quarter's OSS return (its lines, corrections and total); "Write
//!   the BZSt CSV", "Write the ZM CSV", "Export DATEV", "Record as filed" (planned and confirmed
//!   like every action), "Post the journal".
//! - **Evidence:** the sales whose country evidence needs a look, the conflicts, the sales in
//!   blocked countries, and whether the journal's hash chain verifies.
//! - **Projection:** revenue against costs over the months ahead with adjustable assumptions, and
//!   the same months through a merchant of record.
//! - **Costs & assets:** the calculator (customers, cash, one-time costs paid: break-even, runway,
//!   the money needed up front, the five kinds of cost and every amount), the month's actual
//!   costs per stored TB and per customer with their invoices, and the asset register.
//! - **Books:** the year's balance sheet, income statement, taxes and the UG's reserve, the annual
//!   returns' figures, the ledger's trial balance and chain; "Export the books", "Write the
//!   E-Bilanz", "Write the deposit", "Close the year" (planned and confirmed).
//! - **Abroad:** the jurisdictions outside the EU that matter now (sales, alerts, sanctions) and
//!   one jurisdiction's registration checklist.
//!
//! azctl computes everything and writes the files; AzCtl renders it and never files anything
//! itself. The documents' structs take missing fields as defaults and ignore unknown ones, like
//! `model`'s.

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
    /// The dry run's findings (an `error` means nothing may be sent).
    pub checks: Vec<CheckRow>,
    /// Where `--xml` wrote ELSTER's XML.
    pub xml_path: Option<String>,
    /// Purchase invoices of the month whose record looks wrong.
    pub purchase_findings: Vec<String>,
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
    /// `--month`: what the month really cost, from the books.
    pub month: Option<MonthCosts>,
    /// `--model`: the cost model (boxed: it is large and most documents have none).
    pub model: Option<Box<ModelDoc>>,
    pub findings: Vec<String>,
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

/// A dry run's finding.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CheckRow {
    /// `error` (nothing may be sent) | `warn` | `info`.
    pub level: String,
    pub text: String,
}

/// One amount of the cost model.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CostItem {
    pub name: String,
    pub cents: i64,
    /// Where the amount comes from, or "estimate".
    pub note: String,
}

/// The cost model's amounts, by how they grow.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CostModel {
    pub one_time: Vec<CostItem>,
    pub yearly: Vec<CostItem>,
    pub monthly_fixed: Vec<CostItem>,
    pub per_server: Vec<CostItem>,
    pub per_tb: Vec<CostItem>,
    pub per_customer: Vec<CostItem>,
    pub revenue_per_customer_cents: i64,
    pub stored_tb_per_customer: f64,
    pub tb_per_server: f64,
    pub min_servers: i64,
}

/// What the calculator was asked.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelInputs {
    pub customers: i64,
    pub cash_cents: i64,
    pub one_time_paid_cents: i64,
}

/// A month at a number of customers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelPoint {
    pub customers: i64,
    pub servers: i64,
    pub stored_tb: f64,
    pub revenue_cents: i64,
    pub fixed_cents: i64,
    pub servers_cents: i64,
    pub variable_cents: i64,
    pub margin_cents: i64,
}

/// What the model gives: the sums of each kind, break-even, the runway.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelReport {
    pub one_time_cents: i64,
    pub yearly_cents: i64,
    pub monthly_fixed_cents: i64,
    pub per_server_cents: i64,
    pub per_tb_cents: i64,
    pub per_customer_cents: i64,
    /// What a customer leaves a month after the per-customer and per-TB costs.
    pub contribution_cents: i64,
    pub break_even: Option<ModelPoint>,
    pub break_even_with_yearly: Option<ModelPoint>,
    pub now: ModelPoint,
    pub points: Vec<ModelPoint>,
    pub burn_cents: i64,
    pub runway_months: Option<i64>,
    pub upfront_cents: i64,
    pub notes: Vec<String>,
}

/// `finance costs --model`'s model.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelDoc {
    pub model: CostModel,
    pub inputs: ModelInputs,
    pub report: ModelReport,
}

/// A purchase invoice of the books.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InvoiceRow {
    pub id: String,
    pub supplier: String,
    pub number: String,
    pub day: String,
    pub net_cents: i64,
    pub vat_cents: i64,
    /// `domestic-19` | `reverse-charge-eu` | `reverse-charge-foreign` | ...
    pub treatment: String,
    pub category: String,
    /// The month whose UStVA it belongs to.
    pub vat_month: String,
    pub paid: Option<String>,
    pub asset: Option<String>,
    pub note: String,
    pub findings: Vec<String>,
}

/// `finance costs --month`: what a month really cost.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MonthCosts {
    pub month: String,
    pub invoices: Vec<InvoiceRow>,
    pub invoice_cents: i64,
    pub depreciation_cents: i64,
    pub actual_cents: i64,
    pub stored_tb: f64,
    pub customers: i64,
    pub per_tb_cents: Option<i64>,
    pub per_customer_cents: Option<i64>,
}

/// An asset of the register (or one written off as an expense).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssetLine {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub supplier: String,
    pub invoice: String,
    pub acquired: String,
    /// `one-year` | `straight-line` | `immediate` | `pool` | `expense`.
    pub method: String,
    pub life_months: i64,
    pub installed_in: Option<String>,
    pub cost_cents: i64,
    pub opening_cents: i64,
    pub addition_cents: i64,
    pub depreciation_cents: i64,
    pub disposal_cents: i64,
    pub proceeds_cents: i64,
    pub closing_cents: i64,
    pub disposed: Option<String>,
    pub asset_account: String,
    pub depreciation_account: String,
}

/// The register's sums.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssetTotals {
    pub opening_cents: i64,
    pub additions_cents: i64,
    pub depreciation_cents: i64,
    pub disposals_cents: i64,
    pub proceeds_cents: i64,
    pub closing_cents: i64,
    pub gains_cents: i64,
    pub losses_cents: i64,
    pub by_account: BTreeMap<String, i64>,
}

/// A finding of the register.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssetFinding {
    pub id: String,
    /// `error` | `warn`.
    pub level: String,
    pub text: String,
}

/// A rented server: no asset, its rent is a cost.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RentedRow {
    pub id: String,
    pub supplier: String,
    pub monthly_cents: i64,
}

/// `finance assets`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssetsDoc {
    pub year: i64,
    pub lines: Vec<AssetLine>,
    pub expensed: Vec<AssetLine>,
    pub totals: AssetTotals,
    pub findings: Vec<AssetFinding>,
    /// No record in error: the year can close.
    pub closable: bool,
    pub rented: Vec<RentedRow>,
    pub notes: Vec<String>,
}

/// An account of the trial balance.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TrialRow {
    pub account: String,
    pub name: String,
    pub debit: i64,
    pub credit: i64,
    /// Debit minus credit.
    pub balance: i64,
}

/// `finance ledger`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LedgerDoc {
    pub year: i64,
    pub records: i64,
    pub verified: bool,
    pub chain_error: Option<String>,
    pub trial_balance: Vec<TrialRow>,
    pub findings: Vec<String>,
}

/// A position of the balance sheet or the income statement.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Position {
    /// `A`, `A.II`, ... on the balance sheet; `1` .. `8` in the income statement.
    pub key: String,
    pub label: String,
    pub cents: i64,
    /// The accounts in it and their amounts.
    pub accounts: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BalanceSheet {
    pub assets: Vec<Position>,
    pub equity_liabilities: Vec<Position>,
    pub total_assets_cents: i64,
    pub total_equity_liabilities_cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IncomeStatement {
    pub lines: Vec<Position>,
}

/// The year's income taxes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct YearTaxes {
    pub profit_before_tax_cents: i64,
    pub loss_used_cents: i64,
    pub loss_carried_cents: i64,
    pub taxable_income_euros: i64,
    pub corporate_tax_cents: i64,
    pub solidarity_cents: i64,
    pub trade_add_backs_cents: i64,
    pub trade_income_euros: i64,
    pub trade_loss_carried_cents: i64,
    pub trade_tax_base_cents: i64,
    pub trade_tax_cents: i64,
    pub corporate_prepaid_cents: i64,
    pub trade_prepaid_cents: i64,
    pub corporate_provision_cents: i64,
    pub trade_provision_cents: i64,
}

/// The UG's statutory reserve: a quarter of the year's surplus less the loss carried.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Reserve {
    pub loss_carried_before_cents: i64,
    pub allocation_cents: i64,
    pub total_cents: i64,
}

/// Whether the company is a micro company, and from what.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Micro {
    pub total_assets_cents: i64,
    pub revenue_cents: i64,
    pub micro: bool,
}

/// `finance yearend`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct YearEndDoc {
    pub year: i64,
    pub balance_sheet: BalanceSheet,
    pub income_statement: IncomeStatement,
    pub taxes: YearTaxes,
    pub reserve: Reserve,
    pub net_income_cents: i64,
    /// The closing bookings are in the books and the year's figures frozen.
    pub posted: bool,
    pub micro: Micro,
    pub findings: Vec<String>,
    pub register_closable: bool,
    pub notes: Vec<String>,
}

/// A line of a return's form.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FormLine {
    pub label: String,
    pub value: String,
}

/// A return's lines and what remains to pay (negative: a refund).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReturnFigures {
    pub lines: Vec<FormLine>,
    pub remaining_cents: i64,
    pub loss_carried_cents: i64,
}

/// The annual VAT return's sums.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VatYear {
    pub prepaid_cents: i64,
    pub remaining_cents: i64,
}

/// `finance annual`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AnnualDoc {
    pub year: i64,
    pub vat: VatYear,
    pub corporate: ReturnFigures,
    pub trade: ReturnFigures,
    pub notes: Vec<String>,
}

/// A file azctl wrote.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FileRow {
    pub name: String,
    pub path: String,
    pub bytes: i64,
    pub what: String,
}

/// `finance export`, `finance ebilanz`, `finance deposit`: the files written and the checks.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FilesDoc {
    pub year: i64,
    pub files: Vec<FileRow>,
    pub checks: Vec<CheckRow>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ZmLine {
    pub vat_id: String,
    pub net_cents: i64,
    pub entries: i64,
}

/// `finance zm`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ZmDoc {
    pub quarter: String,
    pub lines: Vec<ZmLine>,
    pub csv: Option<String>,
    pub csv_path: Option<String>,
    pub csv_error: Option<String>,
    pub notes: Vec<String>,
}

/// Where a jurisdiction outside the EU stands.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct JStatus {
    pub code: String,
    pub name: String,
    /// `not_taxable` | `blocked` | `ok` | `watch` | `act` | `over` | `register` | `registered` |
    /// `unknown`.
    pub level: String,
    pub share: f64,
    pub sales_cents: i64,
    pub transactions: i64,
    pub counted: f64,
    pub threshold: f64,
    pub currency: String,
    pub policy: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct JAlert {
    pub code: String,
    pub text: String,
}

/// Checkout evidence a jurisdiction would need beyond the country (none of it collected).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EvidenceField {
    /// `region` | `postal_code`.
    pub field: String,
    pub why: String,
}

/// `finance jurisdictions`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct JurisdictionsDoc {
    pub today: String,
    pub table: String,
    pub schema_version: i64,
    pub fx: BTreeMap<String, f64>,
    pub fx_source: String,
    pub registered: Vec<String>,
    pub statuses: Vec<JStatus>,
    pub alerts: Vec<JAlert>,
    pub code: Option<String>,
    pub checklist: Vec<String>,
    pub checkout_rate_permille: Option<i64>,
    pub evidence_fields: Vec<EvidenceField>,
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
    Assets(AssetsDoc),
    Ledger(LedgerDoc),
    Yearend(YearEndDoc),
    Annual(AnnualDoc),
    /// `finance export`, `finance ebilanz`, `finance deposit`.
    Files(FilesDoc),
    Zm(ZmDoc),
    Jurisdictions(JurisdictionsDoc),
}

/// The finance commands AzCtl reads (the actions are action documents: `finance yearend` is one
/// with `--post`).
pub const COMMANDS: [&str; 18] = [
    "finance summary",
    "finance deadlines",
    "finance ustva",
    "finance oss",
    "finance datev",
    "finance evidence",
    "finance journal",
    "finance costs",
    "finance project",
    "finance assets",
    "finance ledger",
    "finance yearend",
    "finance annual",
    "finance export",
    "finance ebilanz",
    "finance deposit",
    "finance zm",
    "finance jurisdictions",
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
        "finance assets" => FinanceBody::Assets(read(v)?),
        "finance ledger" => FinanceBody::Ledger(read(v)?),
        "finance yearend" => FinanceBody::Yearend(read(v)?),
        "finance annual" => FinanceBody::Annual(read(v)?),
        "finance export" | "finance ebilanz" | "finance deposit" => FinanceBody::Files(read(v)?),
        "finance zm" => FinanceBody::Zm(read(v)?),
        "finance jurisdictions" => FinanceBody::Jurisdictions(read(v)?),
        other => return Err(format!("{other} is no finance read")),
    })
}

// ==== the page's fetches ====

/// The tabs.
pub const TABS: [&str; 7] = [
    "Overview",
    "Returns",
    "Evidence",
    "Projection",
    "Costs & assets",
    "Books",
    "Abroad",
];

/// The year the Books tab opens on at `now` (unix seconds): the last one, the one to close.
#[must_use]
pub fn default_year(now: i64) -> String {
    let (y, _, _) = format::civil_from_days(now.div_euclid(86_400));
    format!("{:04}", y - 1)
}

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
        4 => {
            let month = f.finance_month.as_str();
            let mut args = vec!["finance", "costs", "--month", month, "--model"];
            args.extend(f.finance_model.iter().map(String::as_str));
            vec![
                Fetch::new("finance-model", &args),
                Fetch::new("finance-assets", &["finance", "assets"]),
            ]
        }
        5 => {
            let y = f.finance_year.as_str();
            vec![
                Fetch::new("finance-yearend", &["finance", "yearend", "--year", y]),
                Fetch::new("finance-ledger", &["finance", "ledger", "--year", y]),
                Fetch::new("finance-annual", &["finance", "annual", "--year", y]),
            ]
        }
        6 => {
            let mut args = vec!["finance", "jurisdictions"];
            if !f.finance_code.is_empty() {
                args.extend(["--code", f.finance_code.as_str()]);
            }
            vec![Fetch::new("finance-jurisdictions", &args)]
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

/// Euros as typed (`5000`, `5000.50`, `5000,50`): never negative, at most two decimals, no
/// thousands separators. The text with a decimal point.
fn euros_typed(text: &str, what: &str) -> Result<String, String> {
    let t = text.trim().replace(',', ".");
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let bad_frac = t.contains('.') && (!digits(frac) || frac.len() > 2);
    if !digits(whole) || bad_frac || whole.len() > 12 {
        return Err(format!("{what}: {text:?} is not an amount in euros (e.g. 5000 or 5000.50)"));
    }
    Ok(t)
}

/// The calculator's flags after `finance costs --model`; an empty field leaves azctl's own figure
/// (the paying drives now, the cash and paid costs of finance.toml).
///
/// # Errors
/// A field that is not a whole number of customers, or not euros.
pub fn model_args(forms: &Forms) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let customers = forms.get(Field::CalcCustomers).trim();
    if !customers.is_empty() {
        let n: u32 = customers
            .parse()
            .map_err(|_| format!("the customers: {customers:?} is not a whole number"))?;
        if n > 10_000_000 {
            return Err("the customers are at most 10,000,000".to_string());
        }
        out.extend(["--customers".to_string(), n.to_string()]);
    }
    let money = [
        (Field::CalcCash, "--cash", "the cash"),
        (Field::CalcPaid, "--one-time-paid", "the one-time costs paid"),
    ];
    for (field, flag, what) in money {
        let raw = forms.get(field);
        if !raw.trim().is_empty() {
            out.extend([flag.to_string(), euros_typed(raw, what)?]);
        }
    }
    Ok(out)
}

/// A year of the books as typed: four digits, 2000 to 2100.
///
/// # Errors
/// Anything else.
pub fn books_year(text: &str) -> Result<String, String> {
    let t = text.trim();
    let year: Option<u32> = (t.len() == 4).then(|| t.parse().ok()).flatten();
    match year {
        Some(y) if (2000..=2100).contains(&y) => Ok(t.to_string()),
        _ => Err(format!("{t:?} is no year of the books (YYYY)")),
    }
}

/// A jurisdiction's code as typed (`gb`, `us-tx`), in capitals; empty for none.
///
/// # Errors
/// More than ten characters, or anything but letters, digits and dashes.
pub fn abroad_code(text: &str) -> Result<String, String> {
    let t = text.trim().to_ascii_uppercase();
    let fits = t.len() <= 10 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !fits {
        return Err(format!("{t:?} is no jurisdiction code (GB, US-TX, CA-QC)"));
    }
    Ok(t)
}

/// What the Books tab writes into `dir`: `export` (a folder `books-Y`), `ebilanz`
/// (`ebilanz-Y.xml`) or `deposit` (`deposit-Y.html`).
///
/// # Errors
/// Another `what`, or not a year.
pub fn books_args(what: &str, year: &str, dir: &Path) -> Result<Vec<String>, String> {
    let year = books_year(year)?;
    let out = match what {
        "export" => dir.join(format!("books-{year}")),
        "ebilanz" => dir.join(format!("ebilanz-{year}.xml")),
        "deposit" => dir.join(format!("deposit-{year}.html")),
        other => return Err(format!("{other:?} is no file of the books")),
    };
    let out = out.display().to_string();
    let args = ["finance", what, "--year", &year, "--out", &out];
    Ok(args.iter().map(|a| (*a).to_string()).collect())
}

/// `finance ustva <month> --xml <dir>/ustva-<month>.xml`.
///
/// # Errors
/// Not a month (YYYY-MM).
pub fn ustva_xml_args_in(month: &str, dir: &Path) -> Result<Vec<String>, String> {
    let m = month.trim();
    if m.contains('Q') || period_bounds(m).is_none() {
        return Err(format!("{m:?} is no month (YYYY-MM)"));
    }
    let file = dir.join(format!("ustva-{m}.xml")).display().to_string();
    Ok(["finance", "ustva", m, "--xml", file.as_str()]
        .iter()
        .map(|a| (*a).to_string())
        .collect())
}

/// `finance zm <quarter> --csv <dir>/zm-<quarter>.csv`.
///
/// # Errors
/// Not a quarter (YYYY-Qn).
pub fn zm_args_in(quarter: &str, dir: &Path) -> Result<Vec<String>, String> {
    let q = quarter.trim();
    if !q.contains('Q') || period_bounds(q).is_none() {
        return Err(format!("{q:?} is no quarter (YYYY-Qn)"));
    }
    let file = dir.join(format!("zm-{q}.csv")).display().to_string();
    Ok(["finance", "zm", q, "--csv", file.as_str()]
        .iter()
        .map(|a| (*a).to_string())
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

/// [`export_dir`] under the user's home, made if need be.
fn finance_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("no home directory to write the export to")?;
    let dir = export_dir(Path::new(&home));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// A file of [`export_dir`] under the user's home, the directory made if need be.
fn export_file(name: &str) -> Result<String, String> {
    Ok(finance_dir()?.join(name).display().to_string())
}

/// [`ustva_xml_args_in`] the finance folder under the user's home.
///
/// # Errors
/// Not a month, or no folder to write to.
pub fn ustva_xml_args(month: &str) -> Result<Vec<String>, String> {
    ustva_xml_args_in(month, &finance_dir()?)
}

/// [`zm_args_in`] the finance folder under the user's home.
///
/// # Errors
/// Not a quarter, or no folder to write to.
pub fn zm_args(quarter: &str) -> Result<Vec<String>, String> {
    zm_args_in(quarter, &finance_dir()?)
}

/// [`books_args`] in the finance folder under the user's home.
///
/// # Errors
/// Not a year, or no folder to write to.
pub fn books_args_home(what: &str, year: &str) -> Result<Vec<String>, String> {
    books_args(what, year, &finance_dir()?)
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
        4 => costs_tab(&mut col, s, app),
        5 => books(&mut col, s, app),
        6 => abroad(&mut col, s, app),
        _ => overview(&mut col, s, app),
    }
    col.add_child(quiet(
        "azctl computes, checks and writes the files; you upload them in Mein ELSTER, the BZSt \
         portal and the Unternehmensregister (or `azctl finance submit` sends them once ERiC is set \
         up) and pay. Not legal or tax advice: TAX-PLAN.md lists the points to verify.",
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
        "registered" => "registered abroad",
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
        "corporate_tax" => "corporate tax return",
        "trade_tax" => "trade tax return",
        "annual_statements" => "annual statements",
        "adoption" => "adoption of the statements",
        "deposit" => "deposit (Unternehmensregister)",
        "transparency" => "Transparenzregister",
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
            "Outside the EU each country's own threshold counts: the Abroad tab has every \
             jurisdiction, what to register and when.",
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
            for c in &u.checks {
                ustva.add_child(badge(c.text.clone(), check_tone(&c.level)));
            }
            for f in &u.purchase_findings {
                ustva.add_child(badge(f.clone(), Tone::Warn));
            }
            if let Some(p) = &u.xml_path {
                ustva.add_child(badge(format!("XML written: {p}"), Tone::Ok));
            }
            for n in &u.notes {
                ustva.add_child(quiet(n.clone()));
            }
            ustva.add_child(form_row(vec![
                button("Write the UStVA XML", ids::FIN_USTVA_XML, app, Act::FinanceUstvaXml),
                button("Record the UStVA as filed", ids::FIN_FILED_USTVA, app, Act::PlanFiledUstva),
            ]));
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
        button("Write the ZM CSV", ids::FIN_ZM, app, Act::FinanceZm),
        button("Export DATEV", ids::FIN_DATEV, app, Act::FinanceDatev),
        button("Record the OSS return as filed", ids::FIN_FILED_OSS, app, Act::PlanFiledOss),
    ]));
    if let Some(FinanceBody::Zm(z)) = finance_doc(s, "finance-zm", "the ZM", &mut oss) {
        let what = format!("ZM {}: {} line(s)", z.quarter, z.lines.len());
        match (&z.csv_path, &z.csv_error) {
            (Some(p), _) => oss.add_child(badge(format!("{what}, CSV written: {p}"), Tone::Ok)),
            (None, Some(e)) => oss.add_child(badge(format!("{what}, no CSV: {e}"), Tone::Bad)),
            (None, None) => oss.add_child(badge(what, Tone::Muted)),
        }
    }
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
                ("For review", &d.review, "fin-review"),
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

// ---- Costs & assets ----

/// The five kinds of cost: what each sums to and how it counts.
#[must_use]
pub fn model_kinds(m: &ModelDoc) -> Vec<(String, String, String)> {
    let r = &m.report;
    let row = |kind: &str, amount: String, counts: &str| {
        (kind.to_string(), amount, counts.to_string())
    };
    vec![
        row("(a) one-time", format::eur(r.one_time_cents), "apart: the money needed up front"),
        row(
            "(b) yearly",
            format!("{} a year", format::eur(r.yearly_cents)),
            "apart: the runway spreads it over its months",
        ),
        row(
            "(c) monthly fixed",
            format!("{} a month", format::eur(r.monthly_fixed_cents)),
            "break-even",
        ),
        row(
            "(d) per server",
            format!("{} a server-month", format::eur(r.per_server_cents)),
            "break-even; a server more each time the stored TB fill one",
        ),
        row(
            "(e) per stored TB",
            format!("{} a TB-month", format::eur(r.per_tb_cents)),
            "break-even",
        ),
        row(
            "(e) per customer",
            format!("{} a customer-month", format::eur(r.per_customer_cents)),
            "break-even",
        ),
    ]
}

fn treatment_words(t: &str) -> &'static str {
    match t {
        "domestic-19" => "German VAT 19 %",
        "domestic-7" => "German VAT 7 %",
        "reverse-charge-eu" => "reverse charge (EU)",
        "reverse-charge-foreign" => "reverse charge (outside the EU)",
        "eu-goods" => "goods from the EU",
        "exempt" => "exempt",
        "none" => "no VAT",
        "foreign-vat" => "foreign VAT",
        _ => "?",
    }
}

fn costs_tab(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field("Month", Field::FinanceMonth, s, app, ids::FIN_MONTH, "2026-09", 90.0),
        field("Paying customers", Field::CalcCustomers, s, app, ids::CALC_CUSTOMERS, "today's", 110.0),
        field("Cash (EUR)", Field::CalcCash, s, app, ids::CALC_CASH, "finance.toml", 110.0),
        field("One-time paid (EUR)", Field::CalcPaid, s, app, ids::CALC_PAID, "0", 120.0),
        primary("Calculate", ids::FIN_CALC, app, Act::FinanceCalc),
    ]));
    let mut model = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_MODEL));
    let mut month = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_MONTH_COSTS));
    match finance_doc(s, "finance-model", "the cost model", &mut model) {
        Some(FinanceBody::Costs(c)) => {
            match &c.model {
                Some(m) => model_body(&mut model, m, app),
                None => model.add_child(quiet("azctl sent no model (an older azctl?)")),
            }
            match &c.month {
                Some(m) => month_body(&mut month, m, app),
                None => month.add_child(quiet("no month's invoices in the books")),
            }
            for f in &c.findings {
                month.add_child(badge(f.clone(), Tone::Warn));
            }
        }
        _ => model.add_child(pending(s, "finance-model", "cost model")),
    }
    col.add_child(card("Break-even and runway", model));
    col.add_child(card(&format!("Costs of {}", s.filters.finance_month), month));
    let mut assets = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_ASSETS));
    let mut title = "Asset register".to_string();
    match finance_doc(s, "finance-assets", "the asset register", &mut assets) {
        Some(FinanceBody::Assets(a)) => {
            title = format!("Asset register {}", a.year);
            assets_body(&mut assets, a, app);
        }
        _ => assets.add_child(pending(s, "finance-assets", "asset register")),
    }
    col.add_child(card(&title, assets));
}

fn model_body(col: &mut Dom, m: &ModelDoc, app: &RefAny) {
    let r = &m.report;
    let users = |p: &Option<ModelPoint>| {
        p.as_ref().map_or_else(|| "not within reach".to_string(), |p| format!("{} paying users", p.customers))
    };
    let with_yearly = r
        .break_even_with_yearly
        .as_ref()
        .map_or_else(|| "with the yearly costs: never".to_string(), |p| format!("{} with the yearly costs", p.customers));
    let runway = r
        .runway_months
        .map_or_else(|| "nothing burns".to_string(), |n| format!("{n} months"));
    col.add_child(card_row(vec![
        big("Break-even", users(&r.break_even), with_yearly),
        big(
            &format!("A month at {} users", r.now.customers),
            format::eur(r.now.margin_cents),
            format!("each user leaves {}", format::eur(r.contribution_cents)),
        ),
        big("Runway", runway, format!("burning {} a month", format::eur(r.burn_cents))),
        big(
            "Needed up front",
            format::eur(r.upfront_cents),
            "the one-time costs not paid and a year of the yearly ones".to_string(),
        ),
    ]));
    let rows = model_kinds(m)
        .into_iter()
        .map(|(kind, amount, counts)| Row::texts(vec![kind, amount, counts]))
        .collect();
    let cols = [("Kind of cost", 24.0), ("Amount", 30.0), ("Counts for", 46.0)];
    col.add_child(table("fin-model-kinds", &cols, rows, app));
    let rows = r
        .points
        .iter()
        .map(|p| {
            Row::texts(vec![
                p.customers.to_string(),
                p.servers.to_string(),
                format!("{:.1} TB", p.stored_tb),
                format::eur(p.revenue_cents),
                format::eur(p.fixed_cents + p.servers_cents + p.variable_cents),
                format::eur(p.margin_cents),
            ])
        })
        .collect();
    let cols = [
        ("Users", 12.0),
        ("Servers", 12.0),
        ("Stored", 14.0),
        ("Revenue", 20.0),
        ("Costs (c-e)", 21.0),
        ("A month", 21.0),
    ];
    col.add_child(table("fin-model-points", &cols, rows, app));
    let kinds = [
        ("(a)", &m.model.one_time),
        ("(b)", &m.model.yearly),
        ("(c)", &m.model.monthly_fixed),
        ("(d)", &m.model.per_server),
        ("(e) TB", &m.model.per_tb),
        ("(e) user", &m.model.per_customer),
    ];
    let rows = kinds
        .iter()
        .flat_map(|(kind, items)| {
            items.iter().map(move |i| {
                Row::texts(vec![(*kind).to_string(), i.name.clone(), format::eur(i.cents), i.note.clone()])
            })
        })
        .collect();
    let cols = [("", 10.0), ("Cost", 36.0), ("Amount", 14.0), ("Source", 40.0)];
    col.add_child(para("Every amount (edit them in finance.toml [model])".to_string(), look::QUIET));
    col.add_child(table("fin-model-items", &cols, rows, app));
    for n in &r.notes {
        col.add_child(quiet(n.clone()));
    }
}

fn month_body(col: &mut Dom, m: &MonthCosts, app: &RefAny) {
    let or_dash = |v: Option<i64>| v.map_or_else(|| "-".to_string(), format::eur);
    col.add_child(card_row(vec![
        big(
            "Actual costs",
            format::eur(m.actual_cents),
            format!(
                "invoices {} and write-offs {}",
                format::eur(m.invoice_cents),
                format::eur(m.depreciation_cents)
            ),
        ),
        big("Per stored TB", or_dash(m.per_tb_cents), format!("{:.1} TB stored", m.stored_tb)),
        big("Per customer", or_dash(m.per_customer_cents), format!("{} paying", m.customers)),
    ]));
    let rows = m
        .invoices
        .iter()
        .map(|i| {
            Row::texts(vec![
                i.day.clone(),
                i.supplier.clone(),
                i.number.clone(),
                format::eur(i.net_cents),
                treatment_words(&i.treatment).to_string(),
                i.vat_month.clone(),
                i.paid.clone().unwrap_or_else(|| "open".to_string()),
            ])
        })
        .collect();
    let cols = [
        ("Day", 12.0),
        ("Supplier", 20.0),
        ("Invoice", 16.0),
        ("Net", 12.0),
        ("VAT", 18.0),
        ("UStVA", 10.0),
        ("Paid", 12.0),
    ];
    col.add_child(table("fin-invoices", &cols, rows, app));
    for i in &m.invoices {
        for f in &i.findings {
            col.add_child(badge(format!("{} {}: {f}", i.supplier, i.number), Tone::Warn));
        }
    }
}

fn method_words(m: &str) -> &'static str {
    match m {
        "one-year" => "one year (BMF 2022)",
        "straight-line" => "straight-line",
        "immediate" => "low-value, at once",
        "pool" => "pool, 5 years",
        "expense" => "an expense",
        "none" => "rented",
        _ => "?",
    }
}

fn assets_body(col: &mut Dom, a: &AssetsDoc, app: &RefAny) {
    let t = &a.totals;
    col.add_child(card_row(vec![
        big("At the start", format::eur(t.opening_cents), format!("bought {}", format::eur(t.additions_cents))),
        big("Written off", format::eur(t.depreciation_cents), format!("disposed {}", format::eur(t.disposals_cents))),
        big("At the end", format::eur(t.closing_cents), format!("{} asset(s)", a.lines.len())),
    ]));
    col.add_child(if a.closable {
        badge("no record in error: the year can close", Tone::Ok)
    } else {
        badge("records in error: fix them before the year closes", Tone::Bad)
    });
    for f in &a.findings {
        let tone = if f.level == "error" { Tone::Bad } else { Tone::Warn };
        col.add_child(badge(format!("{}: {}", f.id, f.text), tone));
    }
    let rows = a
        .lines
        .iter()
        .map(|l| {
            Row::texts(vec![
                l.label.clone(),
                l.acquired.clone(),
                format!("{} / {}", l.supplier, l.invoice),
                method_words(&l.method).to_string(),
                format::eur(l.cost_cents),
                format::eur(l.depreciation_cents),
                format::eur(l.closing_cents),
                format!("{} / {}", l.asset_account, l.depreciation_account),
            ])
        })
        .collect();
    let cols = [
        ("Asset", 20.0),
        ("Bought", 10.0),
        ("From / invoice", 20.0),
        ("Written off", 12.0),
        ("Cost", 9.0),
        ("This year", 9.0),
        ("Left", 9.0),
        ("Accounts", 11.0),
    ];
    col.add_child(table("fin-assets-table", &cols, rows, app));
    if !a.expensed.is_empty() {
        let rows = a
            .expensed
            .iter()
            .map(|l| {
                Row::texts(vec![
                    l.label.clone(),
                    l.acquired.clone(),
                    l.supplier.clone(),
                    format::eur(l.cost_cents),
                    l.depreciation_account.clone(),
                ])
            })
            .collect();
        let cols = [("Expensed", 36.0), ("Day", 14.0), ("From", 24.0), ("Cost", 14.0), ("Account", 12.0)];
        col.add_child(table("fin-expensed-table", &cols, rows, app));
    }
    for r in &a.rented {
        col.add_child(quiet(format!(
            "{} is rented from {}: {} a month, a cost and no asset",
            r.id,
            r.supplier,
            format::eur(r.monthly_cents)
        )));
    }
    for n in &a.notes {
        col.add_child(quiet(n.clone()));
    }
}

// ---- Books ----

/// A balance sheet's or income statement's positions as table rows (the totals' letters and
/// numbers stand out by their keys).
#[must_use]
pub fn position_rows(positions: &[Position]) -> Vec<Row> {
    positions
        .iter()
        .map(|p| {
            let accounts: Vec<&str> = p.accounts.iter().map(|(a, _)| a.as_str()).collect();
            Row::texts(vec![p.key.clone(), p.label.clone(), format::eur(p.cents), accounts.join(" ")])
        })
        .collect()
}

const POSITION_COLS: [(&str, f32); 4] = [("", 8.0), ("Position", 56.0), ("Amount", 18.0), ("Accounts", 18.0)];

fn files_result(col: &mut Dom, s: &AzCtl) {
    for (key, what) in [
        ("finance-export", "the export"),
        ("finance-ebilanz", "the E-Bilanz"),
        ("finance-deposit", "the deposit"),
    ] {
        if let Some(FinanceBody::Files(f)) = finance_doc(s, key, what, col) {
            for file in &f.files {
                col.add_child(badge(format!("written: {} ({})", file.path, file.what), Tone::Ok));
            }
            for c in &f.checks {
                col.add_child(badge(c.text.clone(), check_tone(&c.level)));
            }
            for n in &f.notes {
                col.add_child(quiet(n.clone()));
            }
        }
    }
}

fn check_tone(level: &str) -> Tone {
    match level {
        "error" => Tone::Bad,
        "warn" => Tone::Warn,
        _ => Tone::Muted,
    }
}

fn books(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field("Year", Field::FinanceYear, s, app, ids::FIN_BOOKS_YEAR, "2025", 70.0),
        primary("Show", ids::FIN_BOOKS_SHOW, app, Act::FinanceBooksYear),
        button("Export the books", ids::FIN_EXPORT, app, Act::FinanceExport),
        button("Write the E-Bilanz", ids::FIN_EBILANZ, app, Act::FinanceEbilanz),
        button("Write the deposit", ids::FIN_DEPOSIT, app, Act::FinanceDeposit),
        button("Close the year", ids::FIN_CLOSE, app, Act::PlanYearend),
    ]));
    let mut files = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_FILES));
    files_result(&mut files, s);
    col.add_child(files);
    let mut ye = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_YEAREND));
    let mut title = format!("Year-end {}", s.filters.finance_year);
    match finance_doc(s, "finance-yearend", "the year-end", &mut ye) {
        Some(FinanceBody::Yearend(y)) => {
            title = format!("Year-end {}", y.year);
            yearend_body(&mut ye, y, app);
        }
        _ => ye.add_child(pending(s, "finance-yearend", "year-end")),
    }
    col.add_child(card(&title, ye));
    let mut annual = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_ANNUAL));
    match finance_doc(s, "finance-annual", "the annual returns", &mut annual) {
        Some(FinanceBody::Annual(a)) => annual_body(&mut annual, a, app),
        _ => annual.add_child(pending(s, "finance-annual", "annual returns")),
    }
    col.add_child(card("Annual returns", annual));
    let mut ledger = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_LEDGER));
    match finance_doc(s, "finance-ledger", "the ledger", &mut ledger) {
        Some(FinanceBody::Ledger(l)) => ledger_body(&mut ledger, l, app),
        _ => ledger.add_child(pending(s, "finance-ledger", "ledger")),
    }
    col.add_child(card("Ledger (SKR 04)", ledger));
}

fn yearend_body(col: &mut Dom, y: &YearEndDoc, app: &RefAny) {
    let t = &y.taxes;
    let taxes = t.corporate_tax_cents + t.solidarity_cents + t.trade_tax_cents;
    col.add_child(card_row(vec![
        big(
            "Net income",
            format::eur(y.net_income_cents),
            if y.posted { "posted and frozen".to_string() } else { "not posted yet".to_string() },
        ),
        big(
            "Income taxes",
            format::eur(taxes),
            format!("loss carried {}", format::eur(t.loss_carried_cents)),
        ),
        big(
            "UG reserve",
            format::eur(y.reserve.total_cents),
            format!("this year {}", format::eur(y.reserve.allocation_cents)),
        ),
    ]));
    if y.micro.micro {
        col.add_child(badge("a micro company: the short forms apply", Tone::Ok));
    } else {
        col.add_child(badge("no micro company: the small company's forms apply", Tone::Warn));
    }
    for f in &y.findings {
        col.add_child(badge(f.clone(), Tone::Bad));
    }
    let b = &y.balance_sheet;
    col.add_child(para(format!("Balance sheet: assets {}", format::eur(b.total_assets_cents)), look::QUIET));
    col.add_child(table("fin-bs-assets", &POSITION_COLS, position_rows(&b.assets), app));
    col.add_child(para(
        format!("Equity and liabilities {}", format::eur(b.total_equity_liabilities_cents)),
        look::QUIET,
    ));
    col.add_child(table("fin-bs-equity", &POSITION_COLS, position_rows(&b.equity_liabilities), app));
    col.add_child(para("Income statement".to_string(), look::QUIET));
    col.add_child(table("fin-pl", &POSITION_COLS, position_rows(&y.income_statement.lines), app));
    col.add_child(facts(vec![
        ("Profit before tax", format::eur(t.profit_before_tax_cents)),
        ("Corporate tax and solidarity", format::eur(t.corporate_tax_cents + t.solidarity_cents)),
        ("Trade tax", format::eur(t.trade_tax_cents)),
        ("Provisions", format::eur(t.corporate_provision_cents + t.trade_provision_cents)),
    ]));
    for n in &y.notes {
        col.add_child(quiet(n.clone()));
    }
}

fn annual_body(col: &mut Dom, a: &AnnualDoc, app: &RefAny) {
    col.add_child(card_row(vec![
        big("VAT to settle", format::eur(a.vat.remaining_cents), format!("UStVAs {}", format::eur(a.vat.prepaid_cents))),
        big("Corporate tax to settle", format::eur(a.corporate.remaining_cents), format!("loss carried {}", format::eur(a.corporate.loss_carried_cents))),
        big("Trade tax to settle", format::eur(a.trade.remaining_cents), format!("loss carried {}", format::eur(a.trade.loss_carried_cents))),
    ]));
    let cols = [("Line", 70.0), ("Value", 30.0)];
    for (what, id, r) in [
        ("Corporate tax (KSt 1)", "fin-kst", &a.corporate),
        ("Trade tax (GewSt 1 A)", "fin-gewst", &a.trade),
    ] {
        col.add_child(para(what.to_string(), look::QUIET));
        let rows = r.lines.iter().map(|l| Row::texts(vec![l.label.clone(), l.value.clone()])).collect();
        col.add_child(table(id, &cols, rows, app));
    }
    for n in &a.notes {
        col.add_child(quiet(n.clone()));
    }
}

fn ledger_body(col: &mut Dom, l: &LedgerDoc, app: &RefAny) {
    col.add_child(match (&l.chain_error, l.verified) {
        (Some(e), _) => badge(format!("the books journal's chain is broken: {e}"), Tone::Bad),
        (None, true) => badge(format!("all {} records verify", l.records), Tone::Ok),
        (None, false) => badge("not verified", Tone::Warn),
    });
    for f in &l.findings {
        col.add_child(badge(f.clone(), Tone::Bad));
    }
    let rows = l
        .trial_balance
        .iter()
        .map(|t| {
            Row::texts(vec![
                t.account.clone(),
                t.name.clone(),
                format::eur(t.debit),
                format::eur(t.credit),
                format::eur(t.balance),
            ])
        })
        .collect();
    let cols = [("Account", 10.0), ("Name", 45.0), ("Debit", 15.0), ("Credit", 15.0), ("Balance", 15.0)];
    col.add_child(table("fin-trial", &cols, rows, app));
}

// ---- Abroad ----

/// The jurisdictions worth a row: with sales, or with something to do or know (sanctions, a
/// registration, a counter near or past its threshold, a counter that cannot be computed).
#[must_use]
pub fn relevant(statuses: &[JStatus]) -> Vec<&JStatus> {
    statuses
        .iter()
        .filter(|s| {
            s.sales_cents != 0
                || s.transactions != 0
                || matches!(
                    s.level.as_str(),
                    "blocked" | "register" | "registered" | "watch" | "act" | "over" | "unknown"
                )
        })
        .collect()
}

fn level_badge(level: &str) -> Dom {
    match level {
        "blocked" => badge("blocked (sanctions)", Tone::Muted),
        "register" => badge("register now", Tone::Bad),
        "over" => badge("over", Tone::Bad),
        "act" => badge("act now", Tone::Bad),
        "watch" => badge("watch", Tone::Warn),
        "registered" => badge("registered", Tone::Ok),
        "unknown" => badge("unknown", Tone::Warn),
        "not_taxable" => badge("not taxed", Tone::Muted),
        _ => badge("ok", Tone::Ok),
    }
}

fn abroad(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field("Jurisdiction", Field::FinanceCode, s, app, ids::FIN_CODE, "GB, US-TX", 110.0),
        primary("Show its checklist", ids::FIN_CODE_SHOW, app, Act::FinanceAbroadCode),
    ]));
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::FIN_ABROAD));
    match finance_doc(s, "finance-jurisdictions", "the jurisdictions", &mut body) {
        Some(FinanceBody::Jurisdictions(j)) => {
            for a in &j.alerts {
                body.add_child(badge(a.text.clone(), Tone::Bad));
            }
            let shown = relevant(&j.statuses);
            let rows = shown
                .iter()
                .map(|x| Row {
                    label: format!("{} {} {}", x.code, x.name, x.level),
                    cells: vec![
                        text(x.code.clone()),
                        text(x.name.clone()),
                        level_badge(&x.level),
                        text(format::eur(x.sales_cents)),
                        text(format::percent(x.share)),
                        para(x.note.clone(), look::QUIET),
                    ],
                    pick: None,
                    picked: false,
                })
                .collect();
            let cols = [
                ("Code", 8.0),
                ("Jurisdiction", 18.0),
                ("", 14.0),
                ("Sales", 12.0),
                ("Of its threshold", 10.0),
                ("Why", 38.0),
            ];
            body.add_child(table("fin-abroad-table", &cols, rows, app));
            body.add_child(quiet(format!(
                "{} of {} jurisdictions shown: the rest have no sales and nothing to do",
                shown.len(),
                j.statuses.len()
            )));
            let registered = if j.registered.is_empty() { "none".to_string() } else { j.registered.join(", ") };
            body.add_child(facts(vec![
                ("Table", format!("{} (schema {})", j.table, j.schema_version)),
                ("Exchange rates", j.fx_source.clone()),
                ("Registered in", registered),
            ]));
            if let Some(code) = &j.code {
                let mut steps = vcol("min-width: 0px;", Vec::new());
                for c in &j.checklist {
                    steps.add_child(para(format!("- {c}"), look::QUIET));
                }
                if let Some(r) = j.checkout_rate_permille {
                    steps.add_child(quiet(format!(
                        "once registered: `azctl finance settings --register {code}:{r}` makes the checkout charge {}",
                        rate(r)
                    )));
                }
                for f in &j.evidence_fields {
                    steps.add_child(quiet(format!("optional evidence {}: {}", f.field, f.why)));
                }
                body.add_child(card(&format!("{code}: registration and filing"), steps));
            }
            for n in &j.notes {
                body.add_child(quiet(n.clone()));
            }
        }
        _ => body.add_child(pending(s, "finance-jurisdictions", "jurisdictions")),
    }
    col.add_child(card("Outside the EU", body));
}

#[cfg(test)]
#[path = "tests/finance_tests.rs"]
mod tests;
