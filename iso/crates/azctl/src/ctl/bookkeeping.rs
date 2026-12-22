//! `azctl finance` for the books of the UG: the asset register (from the sealed `assets`
//! table), the purchase invoices and manual bookings (the hash-chained `books_journal`), the
//! SKR 04 ledger, the year-end, the E-Bilanz, the annual returns, the deposit and the exports.
//! azlin-tax computes everything; this module reads Turso and the keychain, writes the books
//! journal and the files, and shapes the documents (iso/docs/AZCTL-JSON.md).
//!
//! The books journal is append-only: an invoice typed wrong is cancelled by a storno and typed
//! again, never changed. Nothing here stores a person: suppliers are companies, a private seller
//! is "private seller" with the platform's order number, and the shareholders' details of the
//! E-Bilanz and the Transparenzregister are never written down.

use std::collections::BTreeMap;
use std::path::Path;

use azlin_proto::args;
use azlin_proto::hrana::{Check as TxCheck, Tx, TxError};
use azlin_proto::inventory;
use azlin_tax::annual::{self, CorporateTaxReturn, TradeTaxReturn};
use azlin_tax::assets::{self, Asset, Disposal, Method};
use azlin_tax::books::{self, Closing, Payment, Record, Storno};
use azlin_tax::costmodel::{self, Inputs, Model};
use azlin_tax::day::{Day, Month, Period, Quarter};
use azlin_tax::ebilanz::{self, Info};
use azlin_tax::elster::{self, Check, Company, Level};
use azlin_tax::export;
use azlin_tax::journal::{ChainError, GENESIS};
use azlin_tax::ledger::{self, Booking, Tax, TaxPaid, TaxPayment, TrialLine};
use azlin_tax::money::{self, Cents};
use azlin_tax::purchases::{self, Category, Invoice, PurchaseVat, Treatment};
use azlin_tax::returns::{self, ZmLine};
use azlin_tax::skr04;
use azlin_tax::yearend::{self, YearEnd};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config;
use super::control::Ctl;
use super::finance::{self, FiledRow, FinanceConfig};
use super::out::{self, Action};
use super::servers;
use azinit::util::now;

// ---- the company's settings --------------------------------------------------------------------

/// `finance.toml` `[company]`: what the filings say about the company. Business data only; kept on
/// the operator's machine, never in Turso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanyConfig {
    /// Name, address, tax number, VAT ID, register (see `azlin_tax::elster::Company`).
    #[serde(flatten)]
    pub details: Company,
    /// `YYYY-MM-DD` the company was registered: its first fiscal year starts then, and the
    /// Transparenzregister entry is due.
    pub founded: Option<String>,
    /// The business in a few words (the E-Bilanz's Geschäftstätigkeit).
    pub business: String,
    /// The municipality's trade tax multiplier, per cent.
    pub hebesatz_percent: u32,
    /// The ELSTER manufacturer id (Hersteller-ID) the filings carry; the shared test id until the
    /// company has its own.
    pub manufacturer_id: String,
    /// A provision for the year's closing costs (the deposit fee), cents.
    pub closing_costs_cents: Cents,
}

impl Default for CompanyConfig {
    fn default() -> Self {
        CompanyConfig {
            details: Company::default(),
            founded: None,
            business: "Verschlüsselter Cloud-Speicher".into(),
            hebesatz_percent: 400,
            manufacturer_id: elster::TEST_MANUFACTURER_ID.into(),
            closing_costs_cents: 0,
        }
    }
}

impl CompanyConfig {
    /// The founding day, if set and valid.
    #[must_use]
    pub fn founded_day(&self) -> Option<Day> {
        self.founded.as_deref().and_then(Day::parse)
    }

    /// The year-end's settings.
    #[must_use]
    pub fn yearend(&self) -> yearend::Settings {
        yearend::Settings {
            hebesatz_percent: self.hebesatz_percent,
            ug: true,
            closing_costs_cents: self.closing_costs_cents,
        }
    }
}

// ---- the assets ----------------------------------------------------------------------------------

/// An asset of the register with what the books need besides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRecord {
    pub asset: Asset,
    /// The VAT of its purchase (for the booking when no invoice record names it).
    pub vat: Treatment,
    /// A rented server's monthly rent (the cost model's per-server cost).
    pub monthly_rent_cents: Option<Cents>,
}

/// One `assets` row (`id`, the unsealed `inventory::Asset`) as the register's asset. An owned
/// asset needs its price in EUR, its day of purchase and a method the register knows.
pub fn asset_of(id: &str, raw: &inventory::Asset) -> Result<AssetRecord, String> {
    let method = Method::parse(&raw.depreciation_method).ok_or_else(|| {
        format!(
            "{id}: the write-off method {:?} is unknown (one-year, straight-line, immediate, pool, \
             expense or none)",
            raw.depreciation_method
        )
    })?;
    let rented = method == Method::Rented;
    let currency_ok = raw.currency.is_empty() || raw.currency.eq_ignore_ascii_case("EUR");
    if !rented && !currency_ok {
        return Err(format!(
            "{id}: bought in {}: enter the EUR amount at the invoice day's rate",
            raw.currency
        ));
    }
    let cost = raw.purchase_price_cents.unwrap_or(0);
    let acquired = raw.purchase_date.as_deref().and_then(Day::parse);
    let acquired = match (acquired, rented) {
        (Some(d), _) => d,
        (None, true) => Day(0),
        (None, false) => return Err(format!("{id}: no purchase date (YYYY-MM-DD)")),
    };
    if !rented && cost <= 0 {
        return Err(format!("{id}: no purchase price"));
    }
    let disposal = match raw.disposed_on.as_deref() {
        Some(s) => Some(Disposal {
            day: Day::parse(s).ok_or_else(|| format!("{id}: {s:?} is no day (YYYY-MM-DD)"))?,
            proceeds: raw.disposal_proceeds_cents.unwrap_or(0),
            reason: raw.disposal_reason.clone(),
        }),
        None => None,
    };
    let installed_in = (raw.kind == "disk")
        .then(|| raw.server_id.map(|s| format!("server:{s}")))
        .flatten();
    let label = match (&raw.kind[..], raw.server_id) {
        ("server", Some(s)) => format!("server {s}"),
        ("disk", Some(s)) => format!("disk {} in server {s}", id.trim_start_matches("disk:")),
        (k, _) => format!("{k} {id}"),
    };
    // hardware from a business in another EU country is a purchase of goods, not a service
    let vat = match Treatment::parse(&raw.vat_treatment) {
        Some(Treatment::ReverseChargeEu) => Treatment::EuGoods,
        Some(t) => t,
        None => Treatment::NoVat,
    };
    Ok(AssetRecord {
        asset: Asset {
            id: id.to_string(),
            kind: raw.kind.clone(),
            label,
            supplier: raw.supplier.clone(),
            invoice_ref: raw.invoice_ref.clone(),
            acquired,
            cost,
            method,
            life_months: raw.useful_life_months.unwrap_or(0),
            installed_in,
            disposal,
        },
        vat,
        monthly_rent_cents: raw.monthly_rent_cents,
    })
}

/// The purchase of every owned asset that no invoice record names, as an invoice from the asset's
/// own record (its price, day, supplier and invoice number), paid on the day.
#[must_use]
pub fn asset_invoices(assets: &[AssetRecord], invoices: &[Invoice]) -> Vec<Invoice> {
    assets
        .iter()
        .filter(|a| a.asset.method != Method::Rented)
        .filter(|a| {
            !invoices
                .iter()
                .any(|i| i.asset_id.as_deref() == Some(a.asset.id.as_str()))
        })
        .map(|a| {
            let vat = match a.vat {
                Treatment::Domestic19 => {
                    money::div_round(i128::from(a.asset.cost) * 190, 1000) as Cents
                }
                Treatment::Domestic7 => {
                    money::div_round(i128::from(a.asset.cost) * 70, 1000) as Cents
                }
                _ => 0,
            };
            Invoice {
                id: format!("asset:{}", a.asset.id),
                supplier: a.asset.supplier.clone(),
                number: a.asset.invoice_ref.clone(),
                day: a.asset.acquired,
                service_from: None,
                service_to: None,
                net: a.asset.cost,
                vat,
                treatment: a.vat,
                category: if a.asset.method == Method::Expense {
                    Category::Repair
                } else {
                    Category::Asset
                },
                asset_id: Some(a.asset.id.clone()),
                paid: Some(a.asset.acquired),
                note: a.asset.label.clone(),
            }
        })
        .collect()
}

// ---- the books journal ---------------------------------------------------------------------------

/// The books journal's records by kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// `(record seq, invoice)`; the invoice's id is its record's seq.
    pub invoices: Vec<(i64, Invoice)>,
    pub stornos: Vec<(Day, Storno)>,
    pub payments: Vec<Payment>,
    /// Manual bookings, their source `manual:<seq>`.
    pub manual: Vec<Booking>,
    pub closings: Vec<Closing>,
    /// Records that do not parse: the chain still holds them, the books cannot use them.
    pub findings: Vec<String>,
}

/// The records' bodies as the books' payloads.
#[must_use]
pub fn parse_records(records: &[Record]) -> Parsed {
    let mut p = Parsed::default();
    for r in records {
        let bad = |what: &str, e: serde_json::Error| {
            format!("record #{} ({what}) does not parse: {e}", r.seq)
        };
        match r.kind.as_str() {
            books::kind::INVOICE => match serde_json::from_str::<Invoice>(&r.body) {
                Ok(mut inv) => {
                    inv.id = r.seq.to_string();
                    p.invoices.push((r.seq, inv));
                }
                Err(e) => p.findings.push(bad("an invoice", e)),
            },
            books::kind::STORNO => match serde_json::from_str::<Storno>(&r.body) {
                Ok(s) => {
                    // `books::invoices` mirrors an invoice once, by the first storno: a second one
                    // (two writers at once) is shown, not silently dropped (REVIEW28 C6-19)
                    if p.stornos
                        .iter()
                        .any(|(_, first)| first.cancels == s.cancels)
                    {
                        p.findings.push(format!(
                            "record #{} (a storno) cancels invoice #{} again: only the first counts",
                            r.seq, s.cancels
                        ));
                    }
                    p.stornos.push((r.day, s));
                }
                Err(e) => p.findings.push(bad("a storno", e)),
            },
            books::kind::PAYMENT => match serde_json::from_str::<Payment>(&r.body) {
                Ok(pay) => p.payments.push(pay),
                Err(e) => p.findings.push(bad("a payment", e)),
            },
            books::kind::MANUAL => match serde_json::from_str::<Booking>(&r.body) {
                Ok(mut b) => {
                    if !b.source.starts_with("close:") {
                        b.source = format!("manual:{}", r.seq);
                    }
                    p.manual.push(b);
                }
                Err(e) => p.findings.push(bad("a booking", e)),
            },
            books::kind::CLOSING => match serde_json::from_str::<Closing>(&r.body) {
                Ok(c) => p.closings.push(c),
                Err(e) => p.findings.push(bad("a closing", e)),
            },
            other => p
                .findings
                .push(format!("record #{} has the unknown kind {other:?}", r.seq)),
        }
    }
    p
}

/// The tax payments of the returns recorded as paid: a UStVA's Kz 83, an OSS return's total. A
/// later row of the same period (a corrected return, paid again) books what it adds to what the
/// rows before it paid: a UStVA corrected from 100.00 to 80.00 is a payment of 100.00 and a refund
/// of 20.00, not two payments (REVIEW28 C6-2). What nets to nothing books nothing.
#[must_use]
pub fn tax_payments_of(filings: &[FiledRow]) -> Vec<TaxPayment> {
    let mut paid_so_far: BTreeMap<(&str, &str), Cents> = BTreeMap::new();
    filings
        .iter()
        .filter_map(|f| {
            let day = f.paid_day.as_deref().and_then(Day::parse)?;
            let (what, key) = match f.return_kind.as_str() {
                "ustva" => (TaxPaid::Ustva, "kz83_cents"),
                "oss" => (TaxPaid::Oss, "total_vat_cents"),
                _ => return None,
            };
            let figure = f.figures[key].as_i64()?;
            let before = paid_so_far
                .entry((f.return_kind.as_str(), f.period.as_str()))
                .or_insert(0);
            let amount = figure - *before;
            *before = figure;
            (amount != 0).then(|| TaxPayment {
                day,
                what,
                amount,
                reference: format!("{} {}", f.return_kind, f.period),
            })
        })
        .collect()
}

/// Everything the books read.
pub struct Books {
    pub today: Day,
    pub cfg: FinanceConfig,
    pub sales: Vec<azlin_tax::journal::Entry>,
    pub records: Vec<Record>,
    /// The books journal's chain check.
    pub chain: Result<usize, ChainError>,
    pub parsed: Parsed,
    /// The invoices in effect (stornos mirrored, payments applied, the assets' own purchases).
    pub invoices: Vec<Invoice>,
    pub assets: Vec<AssetRecord>,
    /// Assets that could not be read (sealed without the key, wrong records).
    pub asset_findings: Vec<String>,
    pub filings: Vec<FiledRow>,
}

/// The books journal's records. A database without the table is a refusal, never "no records":
/// the books of a database that is not whole would close a year, anchor a filing and write the
/// export from nothing (X-AR3-N6, class A; `books_journal` is tax.sql's, which `schema apply` and
/// the token server's tick both make).
async fn load_records(ctl: &Ctl) -> anyhow::Result<Vec<Record>> {
    let sql = "select seq, day, kind, body, prev_hash, hash from books_journal order by seq";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| super::schema::hint(e, "the books journal is missing"))?;
    Ok(rows
        .iter()
        .map(|r| Record {
            seq: r.i64("seq"),
            day: Day(r.i64("day")),
            kind: r.str("kind"),
            body: r.str("body"),
            prev_hash: r.str("prev_hash"),
            hash: r.str("hash"),
        })
        .collect())
}

/// The `assets` rows, unsealed with the operator's inventory key.
async fn load_assets(ctl: &Ctl, env: &str) -> anyhow::Result<(Vec<AssetRecord>, Vec<String>)> {
    let sql = "select id, sealed from assets order by id";
    let rows = ctl
        .client
        .query(sql, vec![])
        .await
        .map_err(|e| super::schema::hint(e, "the assets table is missing"))?;
    let mut out = Vec::new();
    let mut findings = Vec::new();
    if rows.is_empty() {
        return Ok((out, findings));
    }
    let Some(key) = servers::inventory_key(env, false)? else {
        findings.push(format!(
            "{} asset row(s), but no inventory key in this keychain: they cannot be read",
            rows.len()
        ));
        return Ok((out, findings));
    };
    for r in rows.iter() {
        let id = r.str("id");
        let opened = key
            .unseal_b64(&r.str("sealed"))
            .map_err(|e| format!("{id}: does not unseal: {e}"))
            .and_then(|bytes| {
                serde_json::from_slice::<inventory::Asset>(&bytes)
                    .map_err(|e| format!("{id}: does not parse: {e}"))
            })
            .and_then(|raw| asset_of(&id, &raw));
        match opened {
            Ok(a) => out.push(a),
            Err(why) => findings.push(why),
        }
    }
    Ok((out, findings))
}

/// Reads the books from Turso and the keychain.
pub async fn load(ctl: &Ctl, env: &str) -> anyhow::Result<Books> {
    let cfg = finance::load_config()?;
    let sales = finance::load_journal(ctl, None, None).await?;
    let records = load_records(ctl).await?;
    let chain = books::verify(&records);
    let parsed = parse_records(&records);
    let (assets, asset_findings) = load_assets(ctl, env).await?;
    let mut invoices = books::invoices(&parsed.invoices, &parsed.stornos, &parsed.payments);
    let own = asset_invoices(&assets, &invoices);
    invoices.extend(own);
    Ok(Books {
        today: Day::from_unix(now()),
        cfg,
        sales,
        records,
        chain,
        parsed,
        invoices,
        assets,
        asset_findings,
        filings: finance::load_filings(ctl).await?,
    })
}

impl Books {
    /// The register's assets alone.
    #[must_use]
    pub fn asset_list(&self) -> Vec<Asset> {
        self.assets.iter().map(|a| a.asset.clone()).collect()
    }

    /// The first year of the books: the founding year, else the first record's.
    #[must_use]
    pub fn first_year(&self) -> i64 {
        let days = self
            .sales
            .iter()
            .map(|e| e.day)
            .chain(self.invoices.iter().map(|i| i.day))
            .chain(self.parsed.manual.iter().map(|b| b.day))
            .chain(
                self.assets
                    .iter()
                    .map(|a| a.asset.acquired)
                    .filter(|d| d.0 > 0),
            );
        let first = days.min().map_or(self.today.year(), |d| d.year());
        self.cfg
            .company
            .founded_day()
            .map_or(first, |f| f.year().min(first))
    }

    /// Every booking of the books up to the end of `year`: the sales, the invoices, the write-offs
    /// of every year so far, the tax payments, the manual bookings.
    #[must_use]
    pub fn bookings(&self, year: i64) -> Vec<Booking> {
        let end = Day::from_ymd(year, 12, 31);
        let all = self.asset_list();
        let mut out = ledger::sales(&self.sales, &self.cfg.datev);
        out.extend(ledger::purchases(&self.invoices, &all));
        for y in self.first_year()..=year {
            out.extend(ledger::depreciation(&assets::register(&all, y)));
        }
        out.extend(ledger::tax_payments(&tax_payments_of(&self.filings)));
        out.extend(self.parsed.manual.iter().cloned());
        out.retain(|b| b.day <= end);
        out
    }

    /// The year-end of `year`, and every booking with its closing.
    #[must_use]
    pub fn yearend(&self, year: i64) -> (YearEnd, Vec<Booking>) {
        let mut all = self.bookings(year);
        let ye = yearend::close(&all, year, &self.cfg.company.yearend());
        all.extend(ye.closing.iter().cloned());
        (ye, all)
    }
}

// ---- documents -----------------------------------------------------------------------------------

/// One asset of the register in a year, days as text.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AssetRow {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub supplier: String,
    pub invoice: String,
    pub acquired: String,
    pub method: String,
    pub life_months: u32,
    pub installed_in: Option<String>,
    pub cost_cents: Cents,
    pub opening_cents: Cents,
    pub addition_cents: Cents,
    pub depreciation_cents: Cents,
    pub disposal_cents: Cents,
    pub proceeds_cents: Cents,
    pub closing_cents: Cents,
    pub disposed: Option<String>,
    pub asset_account: String,
    pub depreciation_account: String,
}

fn asset_row(l: &assets::Line) -> AssetRow {
    AssetRow {
        id: l.id.clone(),
        kind: l.kind.clone(),
        label: l.label.clone(),
        supplier: l.supplier.clone(),
        invoice: l.invoice_ref.clone(),
        acquired: l.acquired.to_string(),
        method: l.method.as_str().to_string(),
        life_months: l.life_months,
        installed_in: l.installed_in.clone(),
        cost_cents: l.cost,
        opening_cents: l.opening,
        addition_cents: l.addition,
        depreciation_cents: l.depreciation,
        disposal_cents: l.disposal,
        proceeds_cents: l.proceeds,
        closing_cents: l.closing,
        disposed: l.disposed.map(|d| d.to_string()),
        asset_account: l.asset_account.to_string(),
        depreciation_account: l.depreciation_account.to_string(),
    }
}

/// The register's sums.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AssetTotals {
    pub opening_cents: Cents,
    pub additions_cents: Cents,
    pub depreciation_cents: Cents,
    pub disposals_cents: Cents,
    pub proceeds_cents: Cents,
    pub closing_cents: Cents,
    pub gains_cents: Cents,
    pub losses_cents: Cents,
    pub by_account: BTreeMap<String, Cents>,
}

/// A finding of the register.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FindingRow {
    pub id: String,
    /// `error` | `warn`.
    pub level: String,
    pub text: String,
}

/// `finance assets [--year Y]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AssetsDoc {
    pub year: i64,
    pub lines: Vec<AssetRow>,
    /// Repairs and replacement parts of the year (costs, not assets).
    pub expensed: Vec<AssetRow>,
    pub totals: AssetTotals,
    pub findings: Vec<FindingRow>,
    /// Whether the year may close (no record in error).
    pub closable: bool,
    /// Rented servers and their rent (no assets: running costs).
    pub rented: Vec<RentRow>,
    pub notes: Vec<String>,
}

/// A rented server.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RentRow {
    pub id: String,
    pub supplier: String,
    pub monthly_cents: Cents,
}

/// The register of `year` over `assets`.
#[must_use]
pub fn assets_doc(assets: &[AssetRecord], year: i64) -> AssetsDoc {
    let all: Vec<Asset> = assets.iter().map(|a| a.asset.clone()).collect();
    let r = assets::register(&all, year);
    let t = &r.totals;
    AssetsDoc {
        year,
        lines: r.lines.iter().map(asset_row).collect(),
        expensed: r.expensed.iter().map(asset_row).collect(),
        totals: AssetTotals {
            opening_cents: t.opening,
            additions_cents: t.additions,
            depreciation_cents: t.depreciation,
            disposals_cents: t.disposals,
            proceeds_cents: t.proceeds,
            closing_cents: t.closing,
            gains_cents: t.gains,
            losses_cents: t.losses,
            by_account: t.depreciation_by_account.clone(),
        },
        findings: r
            .findings
            .iter()
            .map(|f| FindingRow {
                id: f.id.clone(),
                level: match f.severity {
                    assets::Severity::Error => "error",
                    assets::Severity::Warn => "warn",
                }
                .into(),
                text: f.text.clone(),
            })
            .collect(),
        closable: r.closable(),
        rented: assets
            .iter()
            .filter(|a| a.asset.method == Method::Rented)
            .map(|a| RentRow {
                id: a.asset.id.clone(),
                supplier: a.asset.supplier.clone(),
                monthly_cents: a.monthly_rent_cents.unwrap_or(0),
            })
            .collect(),
        notes: vec![
            "One-year life: computer hardware per the BMF letter of 2022-02-22 (IV C 3 - S \
             2190/21/10002 :025), in full in the year of purchase; rack servers are most likely \
             not covered (Small-Scale-Server only). Low-value assets up to EUR 800 net (§ 6 (2) \
             EStG), the pool over EUR 250 up to EUR 1,000 (§ 6 (2a) EStG)."
                .into(),
            "Amounts are net: the input VAT is not part of an asset's cost (§ 9b EStG).".into(),
        ],
    }
}

/// One purchase invoice as the documents show it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct InvoiceRow {
    pub id: String,
    pub supplier: String,
    pub number: String,
    pub day: String,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub treatment: String,
    pub category: String,
    /// The UStVA month it belongs to.
    pub vat_month: String,
    pub paid: Option<String>,
    pub asset: Option<String>,
    pub note: String,
    /// What is wrong or doubtful about it.
    pub findings: Vec<String>,
}

fn invoice_row(i: &Invoice) -> InvoiceRow {
    InvoiceRow {
        id: i.id.clone(),
        supplier: i.supplier.clone(),
        number: i.number.clone(),
        day: i.day.to_string(),
        net_cents: i.net,
        vat_cents: i.vat,
        treatment: i.treatment.as_str().to_string(),
        category: i.category.as_str().to_string(),
        vat_month: purchases::tax_month(i).to_string(),
        paid: i.paid.map(|d| d.to_string()),
        asset: i.asset_id.clone(),
        note: i.note.clone(),
        findings: purchases::check(i),
    }
}

/// A month's actual costs.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MonthCosts {
    pub month: String,
    /// The month's invoices (by the month their service covers).
    pub invoices: Vec<InvoiceRow>,
    /// Their costs: the net, plus VAT that cannot be deducted; assets bought are not in it.
    pub invoice_cents: Cents,
    /// A twelfth of the year's write-offs.
    pub depreciation_cents: Cents,
    pub actual_cents: Cents,
    /// The customers' stored TB and the paying customers, as counted now.
    pub stored_tb: f64,
    pub customers: u64,
    pub per_tb_cents: Option<Cents>,
    pub per_customer_cents: Option<Cents>,
}

/// The costs of `month`: the invoices covering it and a twelfth of the year's write-offs, per
/// stored TB and per paying customer.
#[must_use]
pub fn month_costs(
    invoices: &[Invoice],
    all_assets: &[Asset],
    month: Month,
    stored_tb: f64,
    customers: u64,
) -> MonthCosts {
    let covers = |i: &Invoice| i.service_from.unwrap_or(i.day).month() == month;
    let mine: Vec<&Invoice> = invoices.iter().filter(|i| covers(i)).collect();
    let cost = |i: &Invoice| match i.treatment {
        Treatment::ForeignVat | Treatment::NoVat | Treatment::Exempt => i.net + i.vat,
        _ => i.net,
    };
    let invoice_cents: Cents = mine
        .iter()
        .filter(|i| i.category != Category::Asset)
        .map(|i| cost(i))
        .sum();
    let depreciation_cents = assets::register(all_assets, month.year).totals.depreciation / 12;
    let actual = invoice_cents + depreciation_cents;
    let per = |n: f64| (n > 0.0).then(|| (actual as f64 / n).round() as Cents);
    MonthCosts {
        month: month.to_string(),
        invoices: mine.iter().map(|i| invoice_row(i)).collect(),
        invoice_cents,
        depreciation_cents,
        actual_cents: actual,
        stored_tb,
        customers,
        per_tb_cents: per(stored_tb),
        per_customer_cents: per(customers as f64),
    }
}

/// The cost model with its report (`finance costs --model`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelDoc {
    pub model: Model,
    pub inputs: Inputs,
    pub report: costmodel::Report,
}

/// `finance ledger [--year Y]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LedgerDoc {
    pub year: i64,
    pub records: usize,
    /// Whether the books journal's chain verifies.
    pub verified: bool,
    pub chain_error: Option<String>,
    pub trial_balance: Vec<TrialLine>,
    pub findings: Vec<String>,
}

/// `finance yearend [--year Y]`.
#[derive(Debug, Clone, Serialize)]
pub struct YearEndDoc {
    /// The year-end itself, its `year` among its fields.
    #[serde(flatten)]
    pub yearend: YearEnd,
    /// Whether the asset register lets the year close.
    pub register_closable: bool,
    pub notes: Vec<String>,
}

/// `finance annual [--year Y]`.
#[derive(Debug, Clone, Serialize)]
pub struct AnnualDoc {
    pub year: i64,
    pub vat: annual::VatAnnual,
    pub corporate: CorporateTaxReturn,
    pub trade: TradeTaxReturn,
    pub notes: Vec<String>,
}

/// A file a command wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FileRow {
    pub name: String,
    pub path: String,
    pub bytes: azlin_proto::units::ByteSize,
    pub what: String,
}

/// `finance export`, `finance ebilanz`, `finance deposit`: what was written and what to check.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FilesDoc {
    pub year: i64,
    pub files: Vec<FileRow>,
    pub checks: Vec<Check>,
    pub notes: Vec<String>,
}

/// `finance zm <quarter>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ZmDoc {
    pub quarter: String,
    pub lines: Vec<ZmLine>,
    pub csv: Option<String>,
    pub csv_path: Option<String>,
    pub csv_error: Option<String>,
    pub notes: Vec<String>,
}

// ---- the read commands ----------------------------------------------------------------------------

fn year_or_now(year: Option<i64>, today: Day) -> i64 {
    year.unwrap_or_else(|| today.year())
}

/// `finance assets [--year Y]`.
pub async fn assets_cmd(ctl: &Ctl, env: &str, year: Option<i64>) -> anyhow::Result<AssetsDoc> {
    let b = load(ctl, env).await?;
    let mut doc = assets_doc(&b.assets, year_or_now(year, b.today));
    for f in &b.asset_findings {
        doc.findings.push(FindingRow {
            id: String::new(),
            level: "error".into(),
            text: f.clone(),
        });
    }
    doc.closable = doc.closable && b.asset_findings.is_empty();
    Ok(doc)
}

/// The paying customers now: active drives paid up to today or later. A count that does not
/// read is an error, never 0 customers (K5: the month's cost per customer came out of nothing).
pub async fn paying_customers(ctl: &Ctl) -> anyhow::Result<u64> {
    let sql = "select count(*) as n from drives where status = 'active' and deleted_at is null \
               and coalesce(period_until, 0) >= ?";
    let rows = ctl.client.query(sql, args![now()]).await?;
    let n = rows
        .first()
        .map(|r| r.i64("n"))
        .ok_or_else(|| anyhow::anyhow!("the paying customers' count answered no row"))?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// What `finance costs` adds to the configured costs: the month's actual costs and, with
/// `--model`, the cost model's report.
#[derive(Debug, Clone, Default)]
pub struct CostsArgs {
    pub month: Option<String>,
    pub model: bool,
    pub customers: Option<u64>,
    pub cash: Option<String>,
    pub one_time_paid: Option<String>,
}

/// The month's costs and the model for `finance costs`.
pub async fn costs_extra(
    ctl: &Ctl,
    env: &str,
    a: &CostsArgs,
) -> anyhow::Result<(MonthCosts, PurchaseVat, Option<ModelDoc>, Vec<String>)> {
    let b = load(ctl, env).await?;
    let month = match a.month.as_deref() {
        Some(m) => Month::parse(m)
            .ok_or_else(|| out::err(out::USAGE, format!("{m:?} is no month: YYYY-MM")))?,
        None => b.today.month(),
    };
    // the disks hold every byte one and a half times (4+2): the customers' share is two thirds
    let raw = super::map::stored_bytes(ctl).await?;
    let stored_tb = raw as f64 / 1.5 / 1e12;
    let customers = match a.customers {
        Some(n) => n,
        None => paying_customers(ctl).await?,
    };
    let all = b.asset_list();
    let costs = month_costs(&b.invoices, &all, month, stored_tb, customers);
    let vat = purchases::purchase_vat(&b.invoices, Period::Month(month));
    let mut findings = b.asset_findings.clone();
    findings.extend(b.parsed.findings.iter().cloned());
    let model = if a.model {
        let inputs = Inputs {
            customers: u32::try_from(customers).unwrap_or(u32::MAX),
            cash_cents: a
                .cash
                .as_deref()
                .map(finance::euros_arg)
                .transpose()?
                .unwrap_or(0),
            one_time_paid_cents: a
                .one_time_paid
                .as_deref()
                .map(finance::euros_arg)
                .transpose()?
                .unwrap_or(0),
        };
        let m = b.cfg.model.clone();
        Some(ModelDoc {
            report: costmodel::report(&m, &inputs),
            model: m,
            inputs,
        })
    } else {
        None
    };
    Ok((costs, vat, model, findings))
}

/// `finance ledger [--year Y]`.
pub async fn ledger_cmd(ctl: &Ctl, env: &str, year: Option<i64>) -> anyhow::Result<LedgerDoc> {
    let b = load(ctl, env).await?;
    let year = year_or_now(year, b.today);
    let all = b.bookings(year);
    let (from, to) = (Day::from_ymd(year, 1, 1), Day::from_ymd(year, 12, 31));
    let mut findings = ledger::check(&all);
    findings.extend(b.parsed.findings.iter().cloned());
    findings.extend(b.asset_findings.iter().cloned());
    for inv in &b.invoices {
        for f in purchases::check(inv) {
            findings.push(format!("invoice {} ({}): {f}", inv.number, inv.supplier));
        }
    }
    // balances carry over: the balance sheet's accounts from the start, the rest for the year
    let mut trial = ledger::trial_balance(&all, Day(i64::MIN), to);
    let year_only = ledger::trial_balance(&all, from, to);
    trial.retain(|l| skr04::section(&l.account).is_some_and(skr04::Section::balance_sheet));
    trial.extend(
        year_only
            .into_iter()
            .filter(|l| !skr04::section(&l.account).is_some_and(skr04::Section::balance_sheet)),
    );
    trial.sort_by(|x, y| x.account.cmp(&y.account));
    Ok(LedgerDoc {
        year,
        records: b.records.len(),
        verified: b.chain.is_ok(),
        chain_error: b.chain.as_ref().err().map(ToString::to_string),
        trial_balance: trial,
        findings,
    })
}

/// `finance yearend [--year Y]`.
pub async fn yearend_cmd(ctl: &Ctl, env: &str, year: Option<i64>) -> anyhow::Result<YearEndDoc> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    Ok(yearend_doc(&b, year))
}

/// The year-end document of `year`.
#[must_use]
pub fn yearend_doc(b: &Books, year: i64) -> YearEndDoc {
    let (mut ye, _) = b.yearend(year);
    let register = assets::register(&b.asset_list(), year);
    if !register.closable() {
        ye.findings
            .push("the asset register has records in error (`finance assets`)".into());
    }
    if let Some(c) = b.parsed.closings.iter().find(|c| c.year == year) {
        if c.net_income_cents != ye.net_income_cents {
            ye.findings.push(format!(
                "the year was closed with a result of EUR {}, the books now say EUR {}: a record \
                 of a closed year changed",
                money::euros(c.net_income_cents),
                money::euros(ye.net_income_cents)
            ));
        }
    }
    YearEndDoc {
        register_closable: register.closable(),
        yearend: ye,
        notes: vec![
            "A micro company (§ 267a HGB): the balance sheet's lettered items, the eight lines of \
             § 275 (5) HGB; drawn up within six months, adopted within eleven, deposited within \
             twelve."
                .into(),
            "`finance yearend --post` puts the provisions into the books and freezes the year's \
             figures; `finance ebilanz` and `finance deposit` file them."
                .into(),
        ],
    }
}

/// `finance annual [--year Y]`.
pub async fn annual_cmd(ctl: &Ctl, env: &str, year: Option<i64>) -> anyhow::Result<AnnualDoc> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    let (ye, _) = b.yearend(year);
    let prepaid: Cents = finance::prepaid_of(&b.filings, year);
    let year_invoices: Vec<Invoice> = b.invoices.clone();
    // the sales as the returns declare them (a sale in another currency at the rate the law
    // names): the entries `finance filed ust_annual`, `ustva` and `summary` compute over. Over the
    // journal's settled euros the year's VAT differed from the return that is filed (REVIEW28-delta
    // MONEY-APPS-16); rates that cannot be read give the journal as it is and a note saying so
    let (sales, fx_notes) =
        finance::amounts_entries(finance::vat_view_for(&b.sales, b.today).await, &b.sales);
    let mut notes = vec![
        "Due by 31 July of the next year when filed without an advisor (§ 149 (2) AO), with \
         the E-Bilanz (§ 5b EStG). Type the lines into Mein ELSTER (USt 2 A, KSt 1, GewSt 1 \
         A) until the ERiC path sends them."
            .into(),
    ];
    notes.extend(fx_notes);
    Ok(AnnualDoc {
        year,
        vat: annual::vat_annual(&sales, &year_invoices, year, prepaid),
        corporate: annual::corporate_tax_return(&ye),
        trade: annual::trade_tax_return(&ye, b.cfg.company.hebesatz_percent),
        notes,
    })
}

/// `finance zm <quarter> [--csv FILE]`.
pub async fn zm_cmd(ctl: &Ctl, quarter: &str, csv: Option<&str>) -> anyhow::Result<ZmDoc> {
    let q = Quarter::parse(quarter)
        .ok_or_else(|| out::err(out::USAGE, format!("{quarter:?} is no quarter: YYYY-Qn")))?;
    let entries = finance::load_journal(ctl, None, None).await?;
    let lines = returns::zm(&entries, q);
    let mut doc = ZmDoc {
        quarter: q.to_string(),
        lines: lines.clone(),
        notes: vec![
            "The ZM lists the sales to businesses in other EU countries (reverse charge), by \
             their VAT ID; ELSTER imports this CSV (format 3.0). Due on the 25th after the \
             quarter."
                .into(),
        ],
        ..ZmDoc::default()
    };
    match elster::zm_csv(&lines) {
        Ok(text) => {
            if let Some(path) = csv {
                std::fs::write(path, &text)?;
                doc.csv_path = Some(path.to_string());
            }
            doc.csv = Some(text);
        }
        Err(e) => doc.csv_error = Some(e),
    }
    Ok(doc)
}

fn write_file(dir: &Path, name: &str, bytes: &[u8], what: &str) -> anyhow::Result<FileRow> {
    let path = dir.join(name);
    std::fs::write(&path, bytes)?;
    Ok(FileRow {
        name: name.to_string(),
        path: path.display().to_string(),
        bytes: azlin_proto::units::ByteSize::of_len(bytes.len()),
        what: what.to_string(),
    })
}

/// The check an export of a year that is not closed carries: the closing bookings the year-end
/// computes are in no record, so they are not in the export (REVIEW28 C6-21).
#[must_use]
pub fn unclosed_year_check(ye: &YearEnd) -> Option<Check> {
    if ye.posted || ye.closing.is_empty() {
        return None;
    }
    Some(Check {
        level: Level::Warn,
        text: format!(
            "the year {} is not closed (`finance yearend --post`): the {} closing booking(s) it would post are in no record and not in this export; export again after it",
            ye.year,
            ye.closing.len()
        ),
    })
}

/// `finance export --year Y --out DIR`: the whole books of a year for an auditor or another
/// program: the bookings, the asset register, the invoices (plain CSV), the DATEV batch. The
/// bookings are those of the books journal: the closing bookings of a year that is not posted
/// were computed, never recorded, and a DATEV batch holding them imported twice (before and after
/// the post) books them twice (REVIEW28 C6-21).
pub async fn export_cmd(
    ctl: &Ctl,
    env: &str,
    year: Option<i64>,
    dir: &str,
) -> anyhow::Result<FilesDoc> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    let (ye, _) = b.yearend(year);
    let all = b.bookings(year);
    let (from, to) = (Day::from_ymd(year, 1, 1), Day::from_ymd(year, 12, 31));
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir)?;
    let in_year: Vec<Booking> = all
        .iter()
        .filter(|x| from <= x.day && x.day <= to)
        .cloned()
        .collect();
    let invoices: Vec<Invoice> = b
        .invoices
        .iter()
        .filter(|i| from <= i.day && i.day <= to)
        .cloned()
        .collect();
    let register = assets::register(&b.asset_list(), year);
    let mut files = vec![
        write_file(
            dir,
            &format!("bookings-{year}.csv"),
            export::bookings_csv(&in_year).as_bytes(),
            "every booking line with its accounts, voucher and source",
        )?,
        write_file(
            dir,
            &format!("assets-{year}.csv"),
            export::register_csv(&register).as_bytes(),
            "the asset register (Anlagenverzeichnis)",
        )?,
        write_file(
            dir,
            &format!("invoices-{year}.csv"),
            export::invoices_csv(&invoices).as_bytes(),
            "the purchase invoices with their VAT month",
        )?,
    ];
    let mut checks: Vec<Check> = unclosed_year_check(&ye).into_iter().collect();
    match azlin_tax::datev::bookings_batch(&in_year, &b.cfg.datev, from, to, now()) {
        Ok(text) => files.push(write_file(
            dir,
            &format!("datev-{year}.csv"),
            &azlin_tax::datev::cp1252(&text),
            "the DATEV Buchungsstapel of the whole books (EXTF 700, Windows-1252)",
        )?),
        Err(e) => checks.push(Check {
            level: Level::Error,
            text: format!("no DATEV batch: {e}"),
        }),
    }
    Ok(FilesDoc {
        year,
        files,
        checks,
        notes: vec![
            "§ 147 (6) AO: the data an auditor may ask for, machine-readable. The invoices \
             themselves (the PDFs) are kept 8 years beside these files."
                .into(),
        ],
    })
}

/// The E-Bilanz's information besides the books.
fn ebilanz_info(b: &Books, year: i64) -> Info {
    let first = b.cfg.company.founded_day().filter(|f| f.year() == year);
    Info {
        fiscal_year_begin: first.unwrap_or(Day::from_ymd(year, 1, 1)),
        fiscal_year_end: Day::from_ymd(year, 12, 31),
        previous: (b.first_year() < year).then(|| {
            (
                Day::from_ymd(year - 1, 1, 1),
                Day::from_ymd(year - 1, 12, 31),
            )
        }),
        created: b.today,
        business: b.cfg.company.business.clone(),
        approved: None,
    }
}

/// `finance ebilanz [--year Y] --out FILE [--elster FILE]`: the XBRL instance, and the ELSTER
/// payload around it.
pub async fn ebilanz_cmd(
    ctl: &Ctl,
    env: &str,
    year: Option<i64>,
    file: &str,
    elster_file: Option<&str>,
) -> anyhow::Result<FilesDoc> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    let (ye, all) = b.yearend(year);
    let previous_equity = if year > b.first_year() {
        let (prev, _) = b.yearend(year - 1);
        let eq = &prev.balance_sheet.equity_liabilities;
        ["A.I", "A.II", "A.III", "A.IV"]
            .iter()
            .filter_map(|k| eq.iter().find(|p| p.key == *k).map(|p| p.cents))
            .sum()
    } else {
        0
    };
    let register = assets::register(&b.asset_list(), year);
    let c = &b.cfg.company.details;
    let inst = ebilanz::instance(
        &all,
        &ye,
        previous_equity,
        Some(&register),
        c,
        &ebilanz_info(&b, year),
    );
    let dir = Path::new(file).parent().unwrap_or_else(|| Path::new("."));
    let name = Path::new(file).file_name().map_or_else(
        || format!("ebilanz-{year}.xbrl"),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut files = vec![write_file(
        dir,
        &name,
        inst.xml.as_bytes(),
        &format!("the E-Bilanz (XBRL, taxonomy {})", ebilanz::TAXONOMY),
    )?];
    let mut checks: Vec<Check> = inst
        .findings
        .iter()
        .map(|f| Check {
            level: Level::Error,
            text: f.clone(),
        })
        .collect();
    checks.extend(ye.findings.iter().map(|f| Check {
        level: Level::Warn,
        text: f.clone(),
    }));
    if !ye.posted {
        checks.push(Check {
            level: Level::Warn,
            text: "the year is not closed yet (`finance yearend --post`): these are the figures \
                   it would close with"
                .into(),
        });
    }
    if let Some(path) = elster_file {
        let payload = ebilanz::wrap_for_elster(&inst.xml, Day::from_ymd(year, 12, 31));
        let manufacturer = &b.cfg.company.manufacturer_id;
        match elster::envelope(
            &payload,
            elster::DataKind::Bilanz,
            c,
            manufacturer,
            env!("CARGO_PKG_VERSION"),
            manufacturer == elster::TEST_MANUFACTURER_ID,
        ) {
            Ok(text) => {
                let p = Path::new(path);
                let dir = p.parent().unwrap_or_else(|| Path::new("."));
                let n = p.file_name().map_or_else(
                    || "ebilanz-elster.xml".to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                files.push(write_file(
                    dir,
                    &n,
                    text.as_bytes(),
                    "the ELSTER transfer for ERiC",
                )?);
            }
            Err(e) => checks.push(Check {
                level: Level::Error,
                text: e,
            }),
        }
    }
    Ok(FilesDoc {
        year,
        files,
        checks,
        notes: vec![
            "The E-Bilanz goes with the corporate tax return (§ 5b EStG, § 31 KStG). ERiC \
             validates it before sending; until the ERiC path is enabled, a test submission \
             (the shared test manufacturer id marks it as a test) shows what ERiC says."
                .into(),
        ],
    })
}

/// `finance deposit [--year Y] --out FILE`: the balance sheet for the Unternehmensregister.
pub async fn deposit_cmd(
    ctl: &Ctl,
    env: &str,
    year: Option<i64>,
    file: &str,
) -> anyhow::Result<FilesDoc> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    let (ye, _) = b.yearend(year);
    let dep = annual::deposit(&ye, &b.cfg.company.details);
    let p = Path::new(file);
    let dir = p.parent().unwrap_or_else(|| Path::new("."));
    let name = p.file_name().map_or_else(
        || format!("deposit-{year}.html"),
        |n| n.to_string_lossy().into_owned(),
    );
    let files = vec![write_file(
        dir,
        &name,
        dep.html.as_bytes(),
        "the balance sheet with the statements below it, for the deposit",
    )?];
    let mut checks = Vec::new();
    if b.cfg.company.details.register_number.is_empty() {
        checks.push(Check {
            level: Level::Error,
            text: "no register number in finance.toml [company] register_number".into(),
        });
    }
    Ok(FilesDoc {
        year,
        files,
        checks,
        notes: vec![
            format!(
                "Deposit (Hinterlegung, § 326 (2) HGB) at www.unternehmensregister.de by {}: \
                 upload or type the balance sheet and the statements below it, and ask for the \
                 deposit instead of the publication.",
                dep.due
            ),
            "The upload formats the register accepts are to be checked at the first deposit."
                .into(),
        ],
    })
}

// ---- the actions ---------------------------------------------------------------------------------

/// What a writer of the books journal read before it decided: the head's `seq`. The write holds
/// only while the journal is still at it ([`append_many`]).
const BOOKS_CHANGED: &str = "the books changed meanwhile: run it again";

/// Appends records `(day, kind, body)` to the books journal, each sealed after the one before it,
/// as ONE transaction: all of them or none. The head is read once; the transaction holds only
/// while the journal still ends where it was read (and, with `expect_head`, where the caller's own
/// read of the books ended), so a second writer's record (a CLI beside the GUI) fails it with
/// [`BOOKS_CHANGED`] instead of chaining after a head the first writer never saw. A year-end that
/// wrote its closing bookings as separate appends and failed between them left a half-closed year
/// that a re-run refused ("closed already") and no command could finish (REVIEW28 C6-3).
async fn append_many(
    ctl: &Ctl,
    items: &[(Day, &str, String)],
    expect_head: Option<i64>,
) -> anyhow::Result<Vec<Record>> {
    azlin_token::tax::ensure_tables(&ctl.client).await?;
    let last = ctl
        .client
        .query(
            "select seq, hash from books_journal order by seq desc limit 1",
            vec![],
        )
        .await?;
    let (seq0, mut prev) = last
        .first()
        .map_or((0, GENESIS.to_string()), |r| (r.i64("seq"), r.str("hash")));
    if expect_head.is_some_and(|seen| seen != seq0) {
        return Err(out::err(out::REFUSED, BOOKS_CHANGED));
    }
    let sql =
        "insert into books_journal(seq, day, kind, body, prev_hash, hash) values(?, ?, ?, ?, ?, ?)";
    let mut tx = Tx::new();
    tx.check(
        TxCheck::Exists(
            "select 1 where coalesce((select max(seq) from books_journal), 0) = ?".to_string(),
            args![seq0],
        ),
        BOOKS_CHANGED,
    );
    let mut records = Vec::with_capacity(items.len());
    for (i, (day, kind, body)) in items.iter().enumerate() {
        let draft = Record {
            seq: 0,
            day: *day,
            kind: (*kind).to_string(),
            body: body.clone(),
            prev_hash: String::new(),
            hash: String::new(),
        };
        let rec = books::seal(draft, seq0 + 1 + i as i64, &prev);
        prev = rec.hash.clone();
        tx.push(azlin_proto::hrana::Stmt::new(
            sql,
            args![
                rec.seq,
                rec.day.0,
                rec.kind.clone(),
                rec.body.clone(),
                rec.prev_hash.clone(),
                rec.hash.clone()
            ],
        ));
        records.push(rec);
    }
    match ctl.client.commit(&tx).await {
        Ok(_) => Ok(records),
        Err(TxError::Refused(why)) => Err(out::err(out::REFUSED, why)),
        Err(TxError::Failed(e)) => Err(e.into()),
    }
}

/// Appends a record to the books journal, sealed after the last one.
async fn append(ctl: &Ctl, day: Day, kind: &str, body: String) -> anyhow::Result<Record> {
    one(append_many(ctl, &[(day, kind, body)], None).await?)
}

/// [`append`] that holds only while the journal still ends at `head`, the `seq` the caller's
/// check (a duplicate invoice, a storno's "cancelled already") read it at.
async fn append_after(
    ctl: &Ctl,
    head: i64,
    day: Day,
    kind: &str,
    body: String,
) -> anyhow::Result<Record> {
    one(append_many(ctl, &[(day, kind, body)], Some(head)).await?)
}

fn one(mut records: Vec<Record>) -> anyhow::Result<Record> {
    anyhow::ensure!(
        records.len() == 1,
        "one record was appended, {} came back",
        records.len()
    );
    Ok(records.remove(0))
}

/// The `seq` the books journal ends at in `records` (none: 0).
fn head_of(records: &[Record]) -> i64 {
    records.last().map_or(0, |r| r.seq)
}

/// What `finance invoice add` records.
#[derive(Debug, Clone, Default)]
pub struct InvoiceArgs {
    pub supplier: String,
    pub number: String,
    pub day: String,
    pub net: String,
    pub vat: Option<String>,
    pub treatment: Option<String>,
    pub category: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub asset: Option<String>,
    pub paid: Option<String>,
    pub note: Option<String>,
}

/// The invoice `a` describes, the known supplier's treatment and category filling the gaps.
pub fn invoice_from(a: &InvoiceArgs) -> anyhow::Result<Invoice> {
    let day = finance::day_arg(&a.day)?;
    let opt_day = |s: &Option<String>| s.as_deref().map(finance::day_arg).transpose();
    let known = purchases::known_supplier(&a.supplier);
    let treatment = match a.treatment.as_deref() {
        Some(t) => Treatment::parse(t)
            .ok_or_else(|| out::err(out::USAGE, format!("{t:?} is no VAT treatment")))?,
        None => known.as_ref().map(|k| k.treatment).ok_or_else(|| {
            out::err(
                out::USAGE,
                format!(
                    "{:?} is no known supplier: give --treatment (domestic-19, reverse-charge-eu, \
                     reverse-charge-foreign, eu-goods, exempt, none, foreign-vat)",
                    a.supplier
                ),
            )
        })?,
    };
    let category = match a.category.as_deref() {
        Some(c) => Category::parse(c)
            .ok_or_else(|| out::err(out::USAGE, format!("{c:?} is no cost category")))?,
        None if a.asset.is_some() => Category::Asset,
        None => known.as_ref().map_or(Category::Other, |k| k.category),
    };
    let net = finance::euros_arg(&a.net)?;
    let vat = match a.vat.as_deref() {
        Some(v) => finance::euros_arg(v)?,
        None => match treatment {
            Treatment::Domestic19 => money::div_round(i128::from(net) * 190, 1000) as Cents,
            Treatment::Domestic7 => money::div_round(i128::from(net) * 70, 1000) as Cents,
            _ => 0,
        },
    };
    Ok(Invoice {
        id: String::new(),
        supplier: a.supplier.trim().to_string(),
        number: a.number.trim().to_string(),
        day,
        service_from: opt_day(&a.from)?,
        service_to: opt_day(&a.to)?,
        net,
        vat,
        treatment,
        category,
        asset_id: a.asset.clone(),
        paid: opt_day(&a.paid)?,
        note: a.note.clone().unwrap_or_default(),
    })
}

/// The record `seq` of an invoice of the same supplier and number as `inv` that no storno
/// cancels, compared trimmed and without case: the same invoice typed twice (a retry after an
/// ambiguous append, or twice by hand) claimed its input VAT twice in Kz 66 (REVIEW28 C6-19). A
/// cancelled one may be recorded again: that is the correction flow.
#[must_use]
pub fn recorded_invoice(parsed: &Parsed, inv: &Invoice) -> Option<i64> {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    parsed
        .invoices
        .iter()
        .find(|(seq, i)| {
            same(&i.supplier, &inv.supplier)
                && same(&i.number, &inv.number)
                && !parsed.stornos.iter().any(|(_, s)| s.cancels == *seq)
        })
        .map(|(seq, _)| *seq)
}

/// `finance invoice add ...`: records a purchase invoice in the books journal.
pub async fn invoice_add(
    ctl: &Ctl,
    a: &InvoiceArgs,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let inv = invoice_from(a)?;
    let records = load_records(ctl).await?;
    if let Some(seq) = recorded_invoice(&parse_records(&records), &inv) {
        let why = format!(
            "invoice {} of {} is recorded already as #{seq}: a corrected one is recorded after `finance invoice storno {seq}`",
            inv.number, inv.supplier
        );
        return Err(out::err(out::REFUSED, why));
    }
    let summary = format!(
        "Record {}'s invoice {} of {}: EUR {} net ({})",
        inv.supplier,
        inv.number,
        inv.day,
        money::euros(inv.net),
        inv.treatment.as_str()
    );
    let mut act = Action::new("finance invoice add", dry_run, summary);
    act.steps.push(format!(
        "append it to the books journal (hash-chained, never changed); its VAT goes into the \
         UStVA of {}",
        purchases::tax_month(&inv)
    ));
    act.steps.push(format!(
        "book it on {} ({})",
        purchases::expense_account(inv.category, inv.treatment),
        skr04::name(purchases::expense_account(inv.category, inv.treatment))
    ));
    act.warnings.extend(purchases::check(&inv));
    if let Some(k) = purchases::known_supplier(&inv.supplier) {
        act.warnings.push(format!("{}: {}", k.name, k.note));
    }
    act.details = json!({ "invoice": invoice_row(&inv) });
    if dry_run {
        return Ok(act);
    }
    let question = format!("record invoice {} of {}?", inv.number, inv.supplier);
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    // held at the head the duplicate check read: a second writer's record fails it
    let rec = append_after(
        ctl,
        head_of(&records),
        inv.day,
        books::kind::INVOICE,
        serde_json::to_string(&inv)?,
    )
    .await?;
    ctl.log_done("ctl", "finance-invoice", Some(&inv.number))
        .await;
    act.finish(json!({ "seq": rec.seq, "hash": rec.hash }));
    Ok(act)
}

/// `finance invoice storno <seq> --reason R`: cancels an invoice record.
pub async fn invoice_storno(
    ctl: &Ctl,
    seq: i64,
    reason: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let records = load_records(ctl).await?;
    let parsed = parse_records(&records);
    let Some((_, inv)) = parsed.invoices.iter().find(|(s, _)| *s == seq) else {
        return Err(out::err(out::USAGE, format!("record #{seq} is no invoice")));
    };
    if parsed.stornos.iter().any(|(_, s)| s.cancels == seq) {
        return Err(out::err(
            out::REFUSED,
            format!("invoice #{seq} is cancelled already"),
        ));
    }
    let today = Day::from_unix(now());
    let summary = format!("Cancel invoice #{seq} ({} {})", inv.supplier, inv.number);
    let mut act = Action::new("finance invoice storno", dry_run, summary);
    act.steps.push(format!(
        "append a storno: the invoice stays in its period, its mirror lands on {today}"
    ));
    act.steps
        .push("record the corrected invoice afterwards with `finance invoice add`".into());
    act.details = json!({ "cancels": seq, "reason": reason });
    if dry_run {
        return Ok(act);
    }
    anyhow::ensure!(
        config::confirm(&format!("cancel invoice #{seq}?"), yes)?,
        "cancelled"
    );
    let body = serde_json::to_string(&Storno {
        cancels: seq,
        reason: reason.to_string(),
    })?;
    // held at the head "cancelled already" was read at: a second storno of it fails
    let rec = append_after(ctl, head_of(&records), today, books::kind::STORNO, body).await?;
    ctl.log_done("ctl", "finance-storno", Some(&seq.to_string()))
        .await;
    act.finish(json!({ "seq": rec.seq }));
    Ok(act)
}

/// `finance invoice paid <seq> --day D`: an open invoice was paid.
pub async fn invoice_paid(
    ctl: &Ctl,
    seq: i64,
    day: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let day = finance::day_arg(day)?;
    let records = load_records(ctl).await?;
    let parsed = parse_records(&records);
    let Some((_, inv)) = parsed.invoices.iter().find(|(s, _)| *s == seq) else {
        return Err(out::err(out::USAGE, format!("record #{seq} is no invoice")));
    };
    let summary = format!(
        "Invoice #{seq} ({} {}) paid on {day}",
        inv.supplier, inv.number
    );
    let mut act = Action::new("finance invoice paid", dry_run, summary);
    act.steps
        .push("append a payment: the payable moves to the bank on that day".into());
    if inv.paid.is_some() || parsed.payments.iter().any(|p| p.invoice == seq) {
        act.warnings.push("it is recorded as paid already".into());
    }
    if dry_run {
        return Ok(act);
    }
    anyhow::ensure!(
        config::confirm(&format!("record invoice #{seq} as paid?"), yes)?,
        "cancelled"
    );
    let body = serde_json::to_string(&Payment { invoice: seq, day })?;
    let rec = append(ctl, day, books::kind::PAYMENT, body).await?;
    act.finish(json!({ "seq": rec.seq }));
    Ok(act)
}

/// What `finance book` records.
#[derive(Debug, Clone, Default)]
pub struct BookArgs {
    pub day: String,
    pub debit: String,
    pub credit: String,
    pub amount: String,
    pub doc: String,
    pub text: String,
    /// `none` | `input-19` | `input-7` | `output-19` | `output-7`.
    pub tax: Option<String>,
}

/// The manual booking `a` describes.
pub fn booking_from(a: &BookArgs) -> anyhow::Result<Booking> {
    let amount = finance::euros_arg(&a.amount)?;
    let vat_of = |rate: u32| {
        let r = i128::from(rate);
        money::div_round(i128::from(amount) * r, 1000 + r) as Cents
    };
    let tax = match a.tax.as_deref().unwrap_or("none") {
        "none" => Tax::None,
        "input-19" => Tax::InputVat {
            rate_permille: 190,
            vat: vat_of(190),
        },
        "input-7" => Tax::InputVat {
            rate_permille: 70,
            vat: vat_of(70),
        },
        "output-19" => Tax::OutputVat {
            rate_permille: 190,
            vat: vat_of(190),
        },
        "output-7" => Tax::OutputVat {
            rate_permille: 70,
            vat: vat_of(70),
        },
        other => {
            return Err(out::err(
                out::USAGE,
                format!("{other:?}: none, input-19, input-7, output-19 or output-7"),
            ))
        }
    };
    let b = Booking {
        day: finance::day_arg(&a.day)?,
        doc: a.doc.trim().to_string(),
        text: a.text.trim().to_string(),
        debit: a.debit.trim().to_string(),
        credit: a.credit.trim().to_string(),
        amount,
        tax,
        source: String::new(),
    };
    let problems = ledger::check(std::slice::from_ref(&b));
    if !problems.is_empty() {
        return Err(out::err(out::USAGE, problems.join("; ")));
    }
    Ok(b)
}

/// `finance book --day D --debit A --credit A --amount EUR --doc X --text T [--tax ..]`.
pub async fn book(ctl: &Ctl, a: &BookArgs, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    let b = booking_from(a)?;
    let summary = format!(
        "Book EUR {} on {}: {} {} to {} {}",
        money::euros(b.amount),
        b.day,
        b.debit,
        skr04::name(&b.debit),
        b.credit,
        skr04::name(&b.credit)
    );
    let mut act = Action::new("finance book", dry_run, summary);
    act.steps.push(
        "append it to the books journal; a mistake is undone by the opposite booking, never by \
         an edit"
            .into(),
    );
    act.details = json!({ "booking": b, "lines": b.lines() });
    if dry_run {
        return Ok(act);
    }
    anyhow::ensure!(config::confirm("record this booking?", yes)?, "cancelled");
    let rec = append(ctl, b.day, books::kind::MANUAL, serde_json::to_string(&b)?).await?;
    ctl.log_done("ctl", "finance-book", Some(&b.doc)).await;
    act.finish(json!({ "seq": rec.seq }));
    Ok(act)
}

/// `finance yearend --post [--year Y]`: books the year's provisions and freezes its figures.
pub async fn yearend_post(
    ctl: &Ctl,
    env: &str,
    year: Option<i64>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let b = load(ctl, env).await?;
    let year = year.unwrap_or(b.today.year() - 1);
    if b.today <= Day::from_ymd(year, 12, 31) {
        return Err(out::err(out::REFUSED, format!("{year} is not over yet")));
    }
    let doc = yearend_doc(&b, year);
    let ye = &doc.yearend;
    if ye.posted || b.parsed.closings.iter().any(|c| c.year == year) {
        return Err(out::err(out::REFUSED, format!("{year} is closed already")));
    }
    if !doc.register_closable {
        return Err(out::err(
            out::REFUSED,
            "the asset register has records in error (`finance assets`)",
        ));
    }
    let summary = format!(
        "Close {year}: result EUR {}, {} closing booking(s)",
        money::euros(ye.net_income_cents),
        ye.closing.len()
    );
    let mut act = Action::new("finance yearend", dry_run, summary);
    for c in &ye.closing {
        act.steps.push(format!(
            "book EUR {} {} to {} ({})",
            money::euros(c.amount),
            c.debit,
            c.credit,
            c.text
        ));
    }
    act.steps.push(
        "freeze the year's figures in a closing record (later changes show as findings)".into(),
    );
    act.warnings.extend(ye.findings.iter().cloned());
    let figures = serde_json::to_string(&json!({
        "balance_sheet": ye.balance_sheet,
        "income_statement": ye.income_statement,
        "taxes": ye.taxes,
        "reserve": ye.reserve,
    }))?;
    act.details = json!({ "net_income_cents": ye.net_income_cents, "closing": ye.closing });
    if dry_run {
        return Ok(act);
    }
    anyhow::ensure!(
        config::confirm(&format!("close {year}?"), yes)?,
        "cancelled"
    );
    let closing_day = Day::from_ymd(year, 12, 31);
    let digest = {
        use sha2::{Digest, Sha256};
        let d: [u8; 32] = Sha256::digest(figures.as_bytes()).into();
        d.iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let closing = Closing {
        year,
        figures,
        digest,
        net_income_cents: ye.net_income_cents,
    };
    // the closing bookings and the closing record that freezes the year are ONE transaction, the
    // record last: a failure leaves no booking behind that would make the year look posted, and
    // a run that failed is simply run again (REVIEW28 C6-3). The books are held at the head the
    // year-end was computed on.
    let mut items: Vec<(Day, &str, String)> = Vec::with_capacity(ye.closing.len() + 1);
    for c in &ye.closing {
        items.push((closing_day, books::kind::MANUAL, serde_json::to_string(c)?));
    }
    items.push((
        closing_day,
        books::kind::CLOSING,
        serde_json::to_string(&closing)?,
    ));
    let written = append_many(ctl, &items, Some(head_of(&b.records))).await?;
    let rec = written
        .last()
        .ok_or_else(|| anyhow::anyhow!("the closing record was not written"))?;
    ctl.log_done("ctl", "finance-yearend", Some(&year.to_string()))
        .await;
    act.finish(json!({ "seq": rec.seq, "records": written.len() }));
    Ok(act)
}

/// The UStVA's purchase side of `period` from the books (the invoices, the assets' purchases).
pub async fn purchase_vat(
    ctl: &Ctl,
    env: &str,
    period: Period,
) -> anyhow::Result<(PurchaseVat, Vec<String>)> {
    let b = load(ctl, env).await?;
    let mut findings = Vec::new();
    for inv in b
        .invoices
        .iter()
        .filter(|i| period.contains(purchases::tax_month(i).first_day()))
    {
        for f in purchases::check(inv) {
            findings.push(format!("invoice {} ({}): {f}", inv.number, inv.supplier));
        }
    }
    Ok((purchases::purchase_vat(&b.invoices, period), findings))
}

/// The company's data for the filings, from the settings.
#[must_use]
pub fn company(cfg: &FinanceConfig) -> Company {
    cfg.company.details.clone()
}

// ---- the submission ------------------------------------------------------------------------------

/// What `finance submit` sends.
#[derive(Debug, Clone)]
pub enum SubmitWhat {
    /// The UStVA of a month or quarter.
    Ustva { period: String, corrected: bool },
    /// The E-Bilanz of a year.
    Ebilanz { year: i64 },
}

/// `finance submit ustva <period> | ebilanz <year> --certificate FILE [--test]`: ERiC checks
/// the filing (the dry run) and, unless `dry_run`, sends it signed with the certificate. A test
/// submission carries ELSTER's test mark and is never processed.
pub async fn submit(
    ctl: &Ctl,
    env: &str,
    what: &SubmitWhat,
    certificate: Option<&str>,
    test: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    submit_with(
        ctl,
        env,
        what,
        certificate,
        test,
        yes,
        dry_run,
        &super::eric::submitter,
        &super::eric::pin,
    )
    .await
}

/// The transfer ticket in the tax office's answer (`<TransferTicket>..</TransferTicket>`), if it
/// carries one that reads.
#[must_use]
pub fn transfer_ticket(answer: &str) -> Option<String> {
    let (_, rest) = answer.split_once("<TransferTicket>")?;
    let (ticket, _) = rest.split_once("</TransferTicket>")?;
    let ticket = ticket.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':');
    (!ticket.is_empty() && ticket.len() <= 200 && ticket.chars().all(plain))
        .then(|| ticket.to_string())
}

/// What a transfer that went out and could not be written down says. The operator must not send
/// it again: the tax office has it (REVIEW28 C6-4).
fn sent_not_recorded(
    label: &str,
    row: &finance::FilingRow,
    answer: &str,
    why: &anyhow::Error,
) -> anyhow::Error {
    let ticket = transfer_ticket(answer);
    let shown: String = answer.chars().take(300).collect();
    let reference = ticket.as_deref().unwrap_or("<the ticket>");
    let seen = match &ticket {
        Some(t) => format!("ticket {t}"),
        None => format!("the answer: {shown}"),
    };
    out::err(
        out::FAILED,
        format!(
            "SENT: ELSTER accepted the transfer of {label} ({seen}); recording it failed ({why:#}). Do not submit again: run `azctl finance filed {} {} --reference {reference}`",
            row.kind, row.period
        ),
    )
}

/// [`submit`] with the submitter and the certificate's PIN given by the caller (tests hand it
/// a stand-in that answers a ticket).
///
/// Everything that can fail is computed BEFORE the send: the figures and the journal entry they
/// cover come from the read that made the envelope, and a period recorded already is refused
/// (a corrected UStVA excepted). After the send only one insert is left, with no read behind it:
/// the ECB's rates and the books were read again there, and a failure of any of them hid a return
/// that was filed. If the insert fails the error says SENT and what to run instead.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn submit_with(
    ctl: &Ctl,
    env: &str,
    what: &SubmitWhat,
    certificate: Option<&str>,
    test: bool,
    yes: bool,
    dry_run: bool,
    make_submitter: &dyn Fn() -> anyhow::Result<Box<dyn super::eric::Submitter>>,
    ask_pin: &dyn Fn() -> anyhow::Result<String>,
) -> anyhow::Result<Action> {
    let b = load(ctl, env).await?;
    let c = b.cfg.company.details.clone();
    let manufacturer = b.cfg.company.manufacturer_id.clone();
    if !test && manufacturer == elster::TEST_MANUFACTURER_ID {
        return Err(out::err(
            out::REFUSED,
            "the shared test manufacturer id sends tests only: put the company's own Hersteller-ID \
             into finance.toml [company] manufacturer_id",
        ));
    }
    let (kind, payload, label, checks, mut row) = match what {
        SubmitWhat::Ustva { period, corrected } => {
            let (doc, seq_to) =
                finance::ustva_at(ctl, env, period, None, None, None, *corrected).await?;
            let xml = elster::ustva_xml(&doc.figures, &c, &manufacturer, b.today, *corrected)
                .map_err(|e| out::err(out::REFUSED, e))?;
            // the figures that went into the envelope, and the journal entry they cover
            let row = finance::FilingRow {
                kind: "ustva".into(),
                period: doc.period.clone(),
                figures: serde_json::to_value(&doc.figures)?,
                journal_seq_to: seq_to,
                filed_day: b.today,
                reference: None,
                paid: None,
                note: None,
            };
            (
                super::eric::Kind::Ustva,
                xml,
                format!("the UStVA {period}"),
                doc.checks,
                row,
            )
        }
        SubmitWhat::Ebilanz { year } => {
            let (ye, all) = b.yearend(*year);
            let register = assets::register(&b.asset_list(), *year);
            let inst =
                ebilanz::instance(&all, &ye, 0, Some(&register), &c, &ebilanz_info(&b, *year));
            let checks = inst
                .findings
                .iter()
                .map(|f| Check {
                    level: Level::Error,
                    text: f.clone(),
                })
                .collect();
            let xml = ebilanz::wrap_for_elster(&inst.xml, Day::from_ymd(*year, 12, 31));
            let row = finance::FilingRow {
                kind: "ebilanz".into(),
                period: year.to_string(),
                figures: json!({ "kind": "ebilanz", "year": year }),
                journal_seq_to: b.sales.last().map_or(0, |e| e.seq),
                filed_day: b.today,
                reference: None,
                paid: None,
                note: None,
            };
            (
                super::eric::Kind::Bilanz,
                xml,
                format!("the E-Bilanz {year}"),
                checks,
                row,
            )
        }
    };
    // a return that is recorded already is sent again only as a corrected UStVA; a test is never
    // recorded and may be sent as often as it is wanted
    if !test {
        let corrected = matches!(
            what,
            SubmitWhat::Ustva {
                corrected: true,
                ..
            }
        );
        let asked = finance::FiledArgs {
            kind: row.kind.clone(),
            period: row.period.clone(),
            corrected,
            ..finance::FiledArgs::default()
        };
        let existing = finance::newest_filing(&b.filings, &row.kind, &row.period);
        if let finance::FilingPlan::Refuse(why) = finance::filing_plan(existing, &asked, None) {
            return Err(out::err(out::REFUSED, why));
        }
    }
    let data_kind = match kind {
        super::eric::Kind::Ustva => elster::DataKind::Ustva,
        super::eric::Kind::Bilanz => elster::DataKind::Bilanz,
    };
    let envelope = elster::envelope(
        &payload,
        data_kind,
        &c,
        &manufacturer,
        env!("CARGO_PKG_VERSION"),
        test,
    )
    .map_err(|e| out::err(out::REFUSED, e))?;
    let blocked: Vec<&Check> = checks.iter().filter(|x| x.level == Level::Error).collect();
    let summary = format!(
        "Send {label} to ELSTER{}",
        if test { " as a test" } else { "" }
    );
    let mut act = Action::new("finance submit", dry_run, summary);
    act.steps
        .push("ERiC checks it (nothing is sent by the check)".into());
    act.steps.push(
        "send it signed with the ELSTER certificate; its PIN is asked now and never stored".into(),
    );
    act.steps
        .push("record the filing with the transfer's answer".into());
    act.warnings
        .extend(checks.iter().map(|x| format!("{:?}: {}", x.level, x.text)));
    let submitter = make_submitter()?;
    let check = submitter.validate(kind, &envelope)?;
    act.details = json!({ "checks": checks, "eric": check, "bytes": envelope.len() });
    if dry_run {
        return Ok(act);
    }
    if !blocked.is_empty() {
        return Err(out::err(
            out::REFUSED,
            "the dry run has errors: fix them first",
        ));
    }
    let Some(cert) = certificate else {
        return Err(out::err(
            out::USAGE,
            "--certificate: the ELSTER certificate (.pfx)",
        ));
    };
    anyhow::ensure!(
        config::confirm(&format!("send {label} to ELSTER?"), yes)?,
        "cancelled"
    );
    let pin = ask_pin()?;
    let answer = submitter.send(kind, &envelope, Path::new(cert), &pin)?;
    ctl.log_done("ctl", "finance-submit", Some(&label)).await;
    // a test is never processed: only a real transfer is recorded as filed
    if !test {
        row.reference =
            Some(transfer_ticket(&answer.server).unwrap_or_else(|| format!("ERiC {}", b.today)));
        row.note = Some(answer.server.chars().take(500).collect());
        if let Err(e) = finance::record_filed(ctl, &row).await {
            return Err(sent_not_recorded(&label, &row, &answer.server, &e));
        }
    }
    act.finish(json!({ "answer": answer }));
    Ok(act)
}

// ---- text for the terminal ------------------------------------------------------------------------

fn eur(c: Cents) -> String {
    format!("EUR {}", money::euros(c))
}

pub fn assets_text(d: &AssetsDoc) -> String {
    let mut out = format!("Asset register {}:\n", d.year);
    for l in &d.lines {
        out.push_str(&format!(
            "  {:<14} {:<10} {} {:>12} write-off {:>12} closing {:>12}  {}\n",
            l.id,
            l.acquired,
            l.method,
            eur(l.cost_cents),
            eur(l.depreciation_cents),
            eur(l.closing_cents),
            l.label
        ));
    }
    for l in &d.expensed {
        out.push_str(&format!(
            "  {:<14} {:<10} repair {:>12}  {}\n",
            l.id,
            l.acquired,
            eur(l.cost_cents),
            l.label
        ));
    }
    let t = &d.totals;
    out.push_str(&format!(
        "opening {} + additions {} - write-off {} - disposals {} = closing {}\n",
        eur(t.opening_cents),
        eur(t.additions_cents),
        eur(t.depreciation_cents),
        eur(t.disposals_cents),
        eur(t.closing_cents)
    ));
    for r in &d.rented {
        out.push_str(&format!(
            "rented: {} from {}, {} a month\n",
            r.id,
            r.supplier,
            eur(r.monthly_cents)
        ));
    }
    for f in &d.findings {
        out.push_str(&format!("{}: {} {}\n", f.level, f.id, f.text));
    }
    out
}

pub fn month_text(m: &MonthCosts) -> String {
    let per = |v: Option<Cents>| v.map_or_else(|| "-".to_string(), eur);
    let mut out = format!(
        "{}: invoices {} + write-offs {} = {}; {:.2} TB stored, {} customers: {} per TB, {} per \
         customer\n",
        m.month,
        eur(m.invoice_cents),
        eur(m.depreciation_cents),
        eur(m.actual_cents),
        m.stored_tb,
        m.customers,
        per(m.per_tb_cents),
        per(m.per_customer_cents)
    );
    for i in &m.invoices {
        out.push_str(&format!(
            "  {} {} {} {} ({})\n",
            i.day,
            i.supplier,
            i.number,
            eur(i.net_cents),
            i.treatment
        ));
    }
    out
}

pub fn model_text(m: &ModelDoc) -> String {
    let r = &m.report;
    let mut out = format!(
        "Cost model: one-time {}, yearly {}, monthly fixed {}, per server {}, per TB {}, per \
         customer {}\n",
        eur(r.one_time_cents),
        eur(r.yearly_cents),
        eur(r.monthly_fixed_cents),
        eur(r.per_server_cents),
        eur(r.per_tb_cents),
        eur(r.per_customer_cents)
    );
    match &r.break_even {
        Some(p) => out.push_str(&format!(
            "break-even at {} customers on {} server(s)\n",
            p.customers, p.servers
        )),
        None => out.push_str("no break-even\n"),
    }
    if let Some(p) = &r.break_even_with_yearly {
        out.push_str(&format!(
            "with the yearly costs spread: {} customers\n",
            p.customers
        ));
    }
    match r.runway_months {
        Some(n) => out.push_str(&format!(
            "burning {} a month: the cash lasts {n} month(s)\n",
            eur(-r.burn_cents)
        )),
        None => out.push_str(&format!("earning {} a month\n", eur(r.burn_cents))),
    }
    out.push_str(&format!("needed up front: {}\n", eur(r.upfront_cents)));
    out
}

pub fn ledger_text(d: &LedgerDoc) -> String {
    let mut out = format!(
        "Trial balance {} ({} records, chain {}):\n",
        d.year,
        d.records,
        if d.verified { "verified" } else { "BROKEN" }
    );
    for l in &d.trial_balance {
        out.push_str(&format!(
            "  {} {:<50} {:>14} {:>14} {:>14}\n",
            l.account,
            l.name.chars().take(50).collect::<String>(),
            money::euros(l.debit),
            money::euros(l.credit),
            money::euros(l.balance)
        ));
    }
    if let Some(e) = &d.chain_error {
        out.push_str(&format!("chain: {e}\n"));
    }
    for f in &d.findings {
        out.push_str(&format!("finding: {f}\n"));
    }
    out
}

pub fn yearend_text(d: &YearEndDoc) -> String {
    let ye = &d.yearend;
    let mut out = format!(
        "Year-end {} ({}):\n",
        ye.year,
        if ye.posted { "posted" } else { "not posted" }
    );
    for p in ye
        .balance_sheet
        .assets
        .iter()
        .chain(&ye.balance_sheet.equity_liabilities)
    {
        out.push_str(&format!(
            "  {:<6} {:<60} {:>14}\n",
            p.key,
            p.label,
            eur(p.cents)
        ));
    }
    for p in &ye.income_statement.lines {
        out.push_str(&format!(
            "  {:<6} {:<60} {:>14}\n",
            p.key,
            p.label,
            eur(p.cents)
        ));
    }
    let t = &ye.taxes;
    out.push_str(&format!(
        "corporate tax {}, solidarity {}, trade tax {}; result {}; UG reserve + {}\n",
        eur(t.corporate_tax_cents),
        eur(t.solidarity_cents),
        eur(t.trade_tax_cents),
        eur(ye.net_income_cents),
        eur(ye.reserve.allocation_cents)
    ));
    for f in &ye.findings {
        out.push_str(&format!("finding: {f}\n"));
    }
    out
}

pub fn annual_text(d: &AnnualDoc) -> String {
    let mut out = format!(
        "Annual returns {}:\nVAT: Kz 83 {} against the UStVAs' {}: {} to settle\n",
        d.year,
        eur(d.vat.ustva.kz83_cents),
        eur(d.vat.prepaid_cents),
        eur(d.vat.remaining_cents)
    );
    out.push_str("KSt 1:\n");
    for l in &d.corporate.lines {
        out.push_str(&format!("  {:<60} {:>14}\n", l.label, l.value));
    }
    out.push_str("GewSt 1 A:\n");
    for l in &d.trade.lines {
        out.push_str(&format!("  {:<60} {:>14}\n", l.label, l.value));
    }
    out
}

pub fn files_text(d: &FilesDoc) -> String {
    let mut out = String::new();
    for f in &d.files {
        out.push_str(&format!(
            "wrote {} ({} bytes): {}\n",
            f.path,
            f.bytes.get(),
            f.what
        ));
    }
    for c in &d.checks {
        out.push_str(&format!("{:?}: {}\n", c.level, c.text));
    }
    for n in &d.notes {
        out.push_str(&format!("note: {n}\n"));
    }
    out
}

pub fn zm_text(d: &ZmDoc) -> String {
    let mut out = format!("ZM {}:\n", d.quarter);
    for l in &d.lines {
        out.push_str(&format!("  {:<16} {:>14}\n", l.vat_id, eur(l.net_cents)));
    }
    if let Some(p) = &d.csv_path {
        out.push_str(&format!("CSV written to {p}\n"));
    }
    if let Some(e) = &d.csv_error {
        out.push_str(&format!("no CSV: {e}\n"));
    }
    out
}

#[cfg(test)]
#[path = "bookkeeping_tests.rs"]
mod tests;
