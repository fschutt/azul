//! The Prices page: the price ladders from `azctl --json prices ...` (iso/docs/AZCTL-JSON.md).
//! Three tabs:
//!
//! - **Ladder:** the ladder new customers buy from, each tier's capacity state (sold, or
//!   temporarily unavailable with its reason), the sold quota against the capacity with the
//!   growth alert, the fill of the big tiers, the issuer keys the token server still lacks, every
//!   signed version, the drafts with their plan and Apply (signed with the operator's key on this
//!   computer), and the decisions that are the user's.
//! - **Compute:** the ladder function's inputs (the floor fill and margin, the cost per stored
//!   TB, the undercut, the price endings) and a what-if (customers, the mix, the yearly share,
//!   the fill); its answer: the charts (price and price per TB against size per provider, the
//!   margins per stage), the tiers against the cheapest competitor, the worst case sold out, the
//!   what-if per stage; "Save as draft".
//! - **Changes:** the scheduled moves of a version's customers to another version's prices, and
//!   the form that plans one (the notice the law needs is checked by azctl).
//!
//! azctl computes and signs everything; AzCtl renders it. Customers buy fixed tiers only.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use azul::error::ResultParsedSvgSvgParseError;
use azul::image::ImageRef;
use azul::prelude::*;
use azul::svg::{ParsedSvg, SvgFitTo, SvgParseOptions, SvgRenderOptions};

use crate::forms::{Field, Forms};
use crate::pages::{Fetch, Filters};
use crate::ui::{
    badge, big, button, card, card_row, facts, field, form_row, meter, para, primary, quiet,
    segmented, table, vcol, Row, Tone,
};
use crate::view::{pending, slot};
use crate::{format, ids, model::Body, Act, AzCtl, Seg};

// ==== the documents ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TierPrice {
    pub month_cents: i64,
    pub year_cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Tier {
    pub id: String,
    pub quota_bytes: i64,
    pub prices: BTreeMap<String, TierPrice>,
    pub methods: Vec<String>,
    pub yearly_only: bool,
    pub watch_fill: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ladder {
    pub version: u64,
    pub name: String,
    pub currency: String,
    pub active_from: Option<i64>,
    pub active_until: Option<i64>,
    pub tiers: Vec<Tier>,
    pub sell_limit_permille: u32,
    pub growth_alert_permille: u32,
    pub fill_alert_permille: u32,
    pub note: String,
}

impl Ladder {
    fn price(&self, t: &Tier) -> Option<TierPrice> {
        t.prices.get(&self.currency).cloned()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VersionLine {
    pub version: u64,
    pub name: String,
    pub active_from: Option<i64>,
    pub active_until: Option<i64>,
    pub tiers: usize,
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PriceChange {
    pub id: u64,
    pub from_version: u64,
    pub to_version: u64,
    pub tiers: Vec<String>,
    pub announced_at: i64,
    pub effective_at: i64,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub ladder: Ladder,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DraftLine {
    pub name: String,
    pub tiers: usize,
    pub computed: bool,
    pub updated_at: i64,
    pub draft: Draft,
}

/// A tier's state in the gate: `{"state": "open"}` or `{"state": "closed", "reason": ..}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GateState {
    pub state: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CapacityTier {
    pub id: String,
    pub quota_bytes: i64,
    pub state: GateState,
    pub sold_drives: u64,
    pub sold_bytes: u64,
    pub watch_fill: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Trend {
    pub permille: u32,
    pub per_30_days_permille: i64,
    pub days_to_full: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Fill {
    pub tier: String,
    pub trend: Option<Trend>,
    pub alert: bool,
    pub samples: usize,
}

/// The token server's capacity status, as it wrote it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CapacityStatus {
    pub at: i64,
    pub ladder_version: u64,
    pub stage: Option<String>,
    pub map_epoch: Option<u64>,
    pub usable_bytes: Option<u64>,
    pub limit_bytes: u64,
    pub sold_bytes: u64,
    pub free_bytes: u64,
    pub used_permille: u32,
    pub growth_alert: bool,
    pub growth_alert_permille: u32,
    pub fill_alert_permille: u32,
    pub tiers: Vec<CapacityTier>,
    pub fills: Vec<Fill>,
    pub missing_issuer_keys: Vec<String>,
    pub trusted: bool,
    pub dev: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Margin {
    pub net_cents_month: i64,
    pub cents_month: i64,
    pub permille: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FillMargin {
    pub fill_permille: u32,
    pub month: Option<Margin>,
    pub year: Margin,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageMargins {
    pub stage: String,
    pub label: String,
    pub fills: Vec<FillMargin>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TierMargins {
    pub tier: String,
    pub size_gb: u32,
    pub month_cents: Option<i64>,
    pub year_cents: i64,
    pub stages: Vec<StageMargins>,
}

/// `prices show`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShowDoc {
    pub active: Option<Ladder>,
    pub versions: Vec<VersionLine>,
    pub changes: Vec<PriceChange>,
    pub scheduled: Vec<PriceChange>,
    pub refused: Vec<Value>,
    pub drafts: Vec<DraftLine>,
    pub capacity: Option<CapacityStatus>,
    pub capacity_at: Option<i64>,
    pub margins: Vec<TierMargins>,
    pub missing_issuer_keys: Vec<String>,
    pub year: i64,
    pub open_decisions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Competitor {
    pub provider: String,
    pub plan: String,
    pub size_gb: u32,
    pub cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Price {
    pub size_gb: u32,
    pub month_cents: i64,
    pub year_cents: i64,
    pub floor_month_cents: i64,
    pub floor_year_cents: i64,
    pub competitor_month: Option<Competitor>,
    pub competitor_year: Option<Competitor>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Exposure {
    pub size_gb: u32,
    pub period: String,
    pub cents_month: i64,
    pub per_tb_cents_month: i64,
    pub sold_out_cents_month: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageWorst {
    pub stage: String,
    pub label: String,
    pub usable_tb: u32,
    pub worst: Option<Exposure>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Scenario {
    pub customers: u32,
    pub revenue_cents_month: i64,
    pub fees_cents_month: i64,
    pub support_cents_month: i64,
    pub infra_cents_month: i64,
    pub profit_cents_month: i64,
    pub sold_out_customers: u64,
    pub sold_out_profit_cents_month: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScenarioDoc {
    pub stage: String,
    pub label: String,
    pub result: Scenario,
}

/// One chart as azctl drew it, light and dark.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Chart {
    pub id: String,
    pub title: String,
    pub svg: String,
    pub svg_dark: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CompetitorTable {
    pub version: u64,
    pub read_on: String,
}

/// `prices compute`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ComputeDoc {
    pub competitors: CompetitorTable,
    pub competitors_signed: bool,
    pub tiers: Vec<Price>,
    pub margins: Vec<TierMargins>,
    pub worst: Vec<StageWorst>,
    pub scenarios: Vec<ScenarioDoc>,
    pub charts: Vec<Chart>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TierChange {
    pub id: String,
    pub before: Option<TierPrice>,
    pub after: Option<TierPrice>,
    pub change: String,
}

/// `prices plan`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PlanDoc {
    pub draft: String,
    pub version: u64,
    pub against: Option<u64>,
    pub tiers: Vec<TierChange>,
    pub closed: Vec<String>,
    pub new_tiers: Vec<String>,
    pub missing_issuer_keys: Vec<String>,
    pub warnings: Vec<String>,
    pub ok: bool,
    pub error: Option<String>,
}

/// A prices document, by its command. It sits boxed in [`crate::model::Body`] already.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum PricesBody {
    Show(ShowDoc),
    Compute(ComputeDoc),
    Plan(PlanDoc),
}

/// The prices commands AzCtl reads (apply, schedule and the drafts are action documents).
pub const COMMANDS: [&str; 3] = ["prices show", "prices compute", "prices plan"];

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
/// The document does not have the command's shape, or the command is not a prices read.
pub fn read_body(command: &str, v: Value) -> Result<PricesBody, String> {
    Ok(match command {
        "prices show" => PricesBody::Show(read(v)?),
        "prices compute" => PricesBody::Compute(read(v)?),
        "prices plan" => PricesBody::Plan(read(v)?),
        other => return Err(format!("{other} is no prices read")),
    })
}

// ==== the page's fetches and fields ====

pub const TABS: [&str; 3] = ["Ladder", "Compute", "Changes"];
pub const SHOW_KEY: &str = "prices-show";
pub const COMPUTE_KEY: &str = "prices-compute";
pub const PLAN_KEY: &str = "prices-plan";

/// What the page fetches on its tab `f.prices_tab`.
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    match f.prices_tab {
        1 => {
            let mut args = vec!["prices", "compute"];
            args.extend(f.prices_compute.iter().map(String::as_str));
            vec![Fetch::new(COMPUTE_KEY, &args)]
        }
        _ => vec![Fetch::new(SHOW_KEY, &["prices", "show"])],
    }
}

/// `prices plan <draft>`, fetched when a draft is picked.
#[must_use]
pub fn plan_fetch(draft: &str) -> Fetch {
    Fetch::new(PLAN_KEY, &["prices", "plan", draft])
}

/// The undercut as azctl takes it: `200GB:25,2TB:10` (tier and percent).
fn undercut_ok(text: &str) -> bool {
    text.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .all(|p| {
            p.split_once(':').is_some_and(|(tier, pct)| {
                let t = tier.trim().to_ascii_uppercase();
                (t.ends_with("GB") || t.ends_with("TB"))
                    && t.len() > 2
                    && pct
                        .trim()
                        .parse::<f64>()
                        .is_ok_and(|v| (0.0..=90.0).contains(&v))
            })
        })
}

/// The Compute tab's fields as `prices compute` flags.
///
/// # Errors
/// A field that is not a number in range, or an undercut or mix that does not read.
pub fn compute_args(forms: &Forms) -> Result<Vec<String>, String> {
    let number = |field: Field, what: &str, max: f64| -> Result<f64, String> {
        let raw = forms.get(field).trim().replace(',', ".");
        let v: f64 = raw
            .parse()
            .map_err(|_| format!("{what}: {raw:?} is not a number"))?;
        if !(0.0..=max).contains(&v) {
            return Err(format!("{what} is between 0 and {max}"));
        }
        Ok(v)
    };
    let fill = number(Field::PriceFloorFill, "the floor fill (%)", 100.0)?;
    if fill < 1.0 {
        return Err("the floor fill is at least 1 %".to_string());
    }
    let margin = number(Field::PriceFloorMargin, "the floor margin (%)", 50.0)?;
    let cost = number(
        Field::PriceCostPerTb,
        "the cost per stored TB (EUR)",
        1000.0,
    )?;
    let undercut = forms.get(Field::PriceUndercut).trim().to_string();
    if !undercut_ok(&undercut) {
        return Err(format!(
            "the undercut {undercut:?} reads as <tier>:<percent>, like 200GB:25,2TB:10"
        ));
    }
    let endings = forms.get(Field::PriceEndings).trim().to_string();
    if endings
        .split(',')
        .any(|e| e.trim().parse::<u32>().map_or(true, |v| v > 99))
    {
        return Err(format!("the endings {endings:?} are cents like 49,99"));
    }
    let customers = number(Field::PriceCustomers, "the customers", 1e7)?;
    let yearly = number(Field::PriceYearly, "the yearly share (%)", 100.0)?;
    let use_fill = number(Field::PriceFill, "the fill (%)", 100.0)?;
    let mix = forms.get(Field::PriceMix).trim().to_string();
    if !undercut_ok(&mix) {
        return Err(format!(
            "the mix {mix:?} reads as <tier>:<percent>, like 100GB:30,1TB:20"
        ));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked ranges
    let pairs = [
        ("--floor-fill", format!("{fill}")),
        ("--floor-margin", format!("{margin}")),
        ("--cost-per-tb", format!("{cost}")),
        ("--undercut", undercut),
        ("--endings", endings),
        ("--customers", format!("{}", customers.round() as u64)),
        (
            "--yearly-permille",
            format!("{}", (yearly * 10.0).round() as u64),
        ),
        (
            "--fill-permille",
            format!("{}", (use_fill * 10.0).round() as u64),
        ),
        ("--mix", mix),
    ];
    Ok(pairs
        .into_iter()
        .flat_map(|(flag, value)| [flag.to_string(), value])
        .collect())
}

/// Each tier of the capacity status: its id, what new customers see, the sold quota.
#[must_use]
pub fn capacity_lines(c: &CapacityStatus) -> Vec<(String, String, String)> {
    c.tiers
        .iter()
        .map(|t| {
            let state = if t.state.state == "open" {
                "sold".to_string()
            } else {
                let why = match t.state.reason.as_str() {
                    "capacity-full" => "full",
                    "capacity-unknown" => "no signed map",
                    "not-ready" => "no issuer key",
                    "not-sold" => "not in the ladder",
                    _ => "closed",
                };
                format!("temporarily unavailable ({why})")
            };
            let sold = format!("{} drives, {}", t.sold_drives, bytes(t.sold_bytes));
            (t.id.clone(), state, sold)
        })
        .collect()
}

// ==== the charts as images ====

/// The charts of the last `prices compute`, drawn: (title, light, dark).
#[derive(Default)]
pub struct ChartImages {
    /// What they were drawn from (the charts' SVG lengths and ids), so a refetch with the same
    /// answer draws nothing again.
    pub key: String,
    pub images: Vec<(String, ImageRef, ImageRef)>,
}

impl std::fmt::Debug for ChartImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChartImages({} charts)", self.images.len())
    }
}

/// The chart width in px the images are drawn at.
const CHART_WIDTH: u32 = 760;

fn draw(svg: &str) -> Option<ImageRef> {
    let parsed = match ParsedSvg::from_string(svg.to_string(), SvgParseOptions::create_default()) {
        ResultParsedSvgSvgParseError::Ok(p) => p,
        ResultParsedSvgSvgParseError::Err(_) => return None,
    };
    let mut options = SvgRenderOptions::create_default();
    options.fit = SvgFitTo::Width(CHART_WIDTH);
    let image = parsed.render(options).into_option()?;
    ImageRef::create_rawimage(image).into_option()
}

/// Draws the charts of the compute document once it arrives (both modes; the view shows the one
/// the system's mode asks for).
pub fn render_charts(s: &mut AzCtl) {
    let Some(Body::Prices(b)) = s.doc(COMPUTE_KEY).map(|d| &d.body) else {
        return;
    };
    let PricesBody::Compute(c) = b.as_ref() else {
        return;
    };
    let key: String = c
        .charts
        .iter()
        .map(|ch| format!("{}:{}:{};", ch.id, ch.svg.len(), ch.svg_dark.len()))
        .collect();
    if key == s.price_charts.key {
        return;
    }
    let images = c
        .charts
        .iter()
        .filter_map(|ch| Some((ch.title.clone(), draw(&ch.svg)?, draw(&ch.svg_dark)?)))
        .collect();
    s.price_charts = ChartImages { key, images };
}

// ==== the view ====

/// The Prices page's body: the tabs, then the chosen tab.
#[must_use]
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    let tab = s.filters.prices_tab;
    col.add_child(form_row(vec![segmented(
        &TABS,
        tab,
        ids::PRICES_TAB,
        app,
        Seg::PricesTab,
    )]));
    match tab {
        1 => compute(&mut col, s, app),
        2 => changes(&mut col, s, app),
        _ => ladder(&mut col, s, app),
    }
    col.add_child(quiet(
        "Customers buy fixed tiers only. A signed version prices new customers; the customers of \
         an older version keep its prices until a scheduled change moves them, with the notice \
         iso/docs/PRICES.md explains.",
    ));
    col
}

fn show_doc<'a>(s: &'a AzCtl, col: &mut Dom) -> Option<&'a ShowDoc> {
    match slot(s, SHOW_KEY, "the price ladders", col).map(|d| &d.body) {
        Some(Body::Prices(b)) => match b.as_ref() {
            PricesBody::Show(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

fn money_text(p: Option<&TierPrice>, yearly_only: bool) -> (String, String) {
    match p {
        Some(p) if yearly_only => ("-".to_string(), format::eur(p.year_cents)),
        Some(p) => (format::eur(p.month_cents), format::eur(p.year_cents)),
        None => ("-".to_string(), "-".to_string()),
    }
}

fn ladder(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_LADDER));
    let Some(d) = show_doc(s, &mut body) else {
        body.add_child(pending(s, SHOW_KEY, "price ladders"));
        col.add_child(card("The ladder", body));
        return;
    };
    let states: BTreeMap<String, (String, String)> = d
        .capacity
        .as_ref()
        .map(|c| {
            capacity_lines(c)
                .into_iter()
                .map(|(id, state, sold)| (id, (state, sold)))
                .collect()
        })
        .unwrap_or_default();
    match &d.active {
        Some(l) => {
            let rows = l
                .tiers
                .iter()
                .map(|t| {
                    let (month, year) = money_text(l.price(t).as_ref(), t.yearly_only);
                    let (state, sold) = states
                        .get(&t.id)
                        .cloned()
                        .unwrap_or_else(|| ("-".to_string(), "-".to_string()));
                    Row::texts(vec![t.id.clone(), month, year, state, sold])
                })
                .collect();
            let cols = [
                ("Tier", 14.0),
                ("A month", 14.0),
                ("A year", 14.0),
                ("New customers", 30.0),
                ("Sold", 28.0),
            ];
            body.add_child(para(
                format!(
                    "Version {} ({}), sold since {}.",
                    l.version,
                    l.name,
                    l.active_from.map_or_else(|| "-".to_string(), format::utc)
                ),
                "",
            ));
            body.add_child(table("prices-active-table", &cols, rows, app));
        }
        None => body.add_child(badge(
            "No signed ladder is active: nothing is sold. Apply a draft below.",
            Tone::Bad,
        )),
    }
    if !d.missing_issuer_keys.is_empty() {
        body.add_child(badge(
            format!(
                "No issuer key served for {} in {}: those tiers are not sold on a Worker (Keys & secrets: issuer keys, then push them).",
                d.missing_issuer_keys.join(", "),
                d.year
            ),
            Tone::Warn,
        ));
    }
    col.add_child(card("The ladder new customers buy from", body));
    if let Some(c) = &d.capacity {
        col.add_child(capacity_card(c, app));
    }
    let rows = d
        .versions
        .iter()
        .map(|v| {
            Row::texts(vec![
                format!("v{}", v.version),
                v.name.clone(),
                v.active_from.map_or_else(|| "-".to_string(), format::utc),
                v.active_until.map_or_else(|| "-".to_string(), format::utc),
                v.tiers.to_string(),
                v.state.clone(),
            ])
        })
        .collect();
    let cols = [
        ("Version", 10.0),
        ("Name", 18.0),
        ("From", 22.0),
        ("Until", 22.0),
        ("Tiers", 10.0),
        ("State", 18.0),
    ];
    col.add_child(card(
        "Signed versions",
        table("prices-versions", &cols, rows, app),
    ));
    col.add_child(drafts_card(d, s, app));
    if !d.open_decisions.is_empty() {
        let mut list = vcol("min-width: 0px;", Vec::new());
        for o in &d.open_decisions {
            list.add_child(para(format!("\u{2022} {o}"), ""));
        }
        col.add_child(card("The user's decisions", list));
    }
}

fn capacity_card(c: &CapacityStatus, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_CAPACITY));
    let used = f64::from(c.used_permille) / 1000.0;
    let tone = if c.growth_alert { Tone::Warn } else { Tone::Ok };
    let growth = f64::from(c.growth_alert_permille) / 1000.0;
    body.add_child(meter(
        used,
        &[growth],
        tone,
        "sold quota against the capacity",
    ));
    let mut head = Vec::new();
    if c.growth_alert {
        head.push(badge("growth alert: order capacity", Tone::Warn));
    }
    body.add_child(facts(vec![
        ("Sold quota", bytes(c.sold_bytes)),
        ("Sellable", bytes(c.limit_bytes)),
        ("Free", bytes(c.free_bytes)),
        ("Stage", c.stage.clone().unwrap_or_else(|| "-".to_string())),
        (
            "Map epoch",
            c.map_epoch
                .map_or_else(|| "-".to_string(), |e| e.to_string()),
        ),
        ("Written", format::utc(c.at)),
    ]));
    for h in head {
        body.add_child(h);
    }
    let rows = c
        .fills
        .iter()
        .map(|f| {
            let (now, pace, full) = f.trend.as_ref().map_or_else(
                || ("-".to_string(), "-".to_string(), "-".to_string()),
                |t| {
                    (
                        format!("{:.1} %", f64::from(t.permille) / 10.0),
                        format!("{:+.1} % in 30 days", t.per_30_days_permille as f64 / 10.0),
                        t.days_to_full
                            .map_or_else(|| "not rising".to_string(), |d| format!("in {d} days")),
                    )
                },
            );
            let state = if f.alert { "ALERT" } else { "ok" };
            Row::texts(vec![f.tier.clone(), now, pace, full, state.to_string()])
        })
        .collect();
    let cols = [
        ("Big tier", 16.0),
        ("Average fill", 18.0),
        ("Pace", 24.0),
        ("Full", 24.0),
        ("", 18.0),
    ];
    body.add_child(table("prices-fills", &cols, rows, app));
    card("Capacity: each sold tier reserves its full quota", body)
}

fn drafts_card(d: &ShowDoc, s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_DRAFTS));
    let pick = s.prices_pick.as_deref();
    let rows = d
        .drafts
        .iter()
        .map(|x| {
            Row::texts(vec![
                x.name.clone(),
                x.tiers.to_string(),
                if x.computed {
                    "the ladder function"
                } else {
                    "by hand"
                }
                .to_string(),
                format::utc(x.updated_at),
            ])
            .picks(
                Act::PricesPick(x.name.clone()),
                pick == Some(x.name.as_str()),
            )
        })
        .collect();
    let cols = [
        ("Draft", 26.0),
        ("Tiers", 12.0),
        ("From", 32.0),
        ("Changed", 30.0),
    ];
    body.add_child(table("prices-drafts-table", &cols, rows, app));
    let mut buttons = vec![button(
        "Seed the drafts\u{2026}",
        ids::PRICES_SEED,
        app,
        Act::PlanPricesSeed,
    )];
    if let Some(name) = pick {
        buttons.push(field(
            "Sold from (empty: now)",
            Field::PriceFrom,
            s,
            app,
            ids::PRICES_FROM,
            "2026-11-01",
            130.0,
        ));
        buttons.push(primary(
            &format!("Apply {name}\u{2026}"),
            ids::PRICES_APPLY,
            app,
            Act::PlanPricesApply(name.to_string()),
        ));
    }
    body.add_child(form_row(buttons));
    if pick.is_some() {
        match slot(s, PLAN_KEY, "the plan", &mut body).map(|d| &d.body) {
            Some(Body::Prices(b)) => {
                if let PricesBody::Plan(p) = b.as_ref() {
                    body.add_child(plan_view(p, app));
                }
            }
            _ => body.add_child(pending(s, PLAN_KEY, "plan")),
        }
    }
    card("Drafts: pick one to see its plan", body)
}

fn plan_view(p: &PlanDoc, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_PLAN));
    body.add_child(para(
        format!(
            "{} would be signed as version {} (active now: {}).",
            p.draft,
            p.version,
            p.against
                .map_or_else(|| "none".to_string(), |v| format!("v{v}"))
        ),
        "",
    ));
    let rows = p
        .tiers
        .iter()
        .map(|t| {
            let (bm, by) = money_text(t.before.as_ref(), false);
            let (am, ay) = money_text(t.after.as_ref(), false);
            Row::texts(vec![t.id.clone(), bm, by, am, ay, t.change.clone()])
        })
        .collect();
    let cols = [
        ("Tier", 14.0),
        ("Now, month", 16.0),
        ("Now, year", 16.0),
        ("Then, month", 16.0),
        ("Then, year", 16.0),
        ("", 22.0),
    ];
    body.add_child(table("prices-plan-table", &cols, rows, app));
    for w in &p.warnings {
        body.add_child(badge(w.clone(), Tone::Warn));
    }
    if let Some(e) = &p.error {
        body.add_child(badge(format!("refused: {e}"), Tone::Bad));
    }
    body
}

fn compute_doc<'a>(s: &'a AzCtl, col: &mut Dom) -> Option<&'a ComputeDoc> {
    match slot(s, COMPUTE_KEY, "the ladder function", col).map(|d| &d.body) {
        Some(Body::Prices(b)) => match b.as_ref() {
            PricesBody::Compute(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

fn compute(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![
        field(
            "No loss at fill %",
            Field::PriceFloorFill,
            s,
            app,
            ids::PRICES_FLOOR_FILL,
            "30",
            90.0,
        ),
        field(
            "Margin at it %",
            Field::PriceFloorMargin,
            s,
            app,
            ids::PRICES_FLOOR_MARGIN,
            "0",
            80.0,
        ),
        field(
            "Stored TB, EUR a month",
            Field::PriceCostPerTb,
            s,
            app,
            ids::PRICES_COST,
            "6.75",
            110.0,
        ),
        field(
            "Undercut",
            Field::PriceUndercut,
            s,
            app,
            ids::PRICES_UNDERCUT,
            "200GB:25,2TB:10",
            150.0,
        ),
        field(
            "Endings",
            Field::PriceEndings,
            s,
            app,
            ids::PRICES_ENDINGS,
            "49,99",
            70.0,
        ),
    ]));
    col.add_child(form_row(vec![
        field(
            "Customers",
            Field::PriceCustomers,
            s,
            app,
            ids::PRICES_CUSTOMERS,
            "100",
            80.0,
        ),
        field(
            "Yearly %",
            Field::PriceYearly,
            s,
            app,
            ids::PRICES_YEARLY,
            "40",
            70.0,
        ),
        field(
            "Fill %",
            Field::PriceFill,
            s,
            app,
            ids::PRICES_FILL,
            "30",
            60.0,
        ),
        field(
            "Mix",
            Field::PriceMix,
            s,
            app,
            ids::PRICES_MIX,
            "100GB:30,1TB:20",
            260.0,
        ),
        primary("Compute", ids::PRICES_COMPUTE, app, Act::PricesCompute),
    ]));
    col.add_child(form_row(vec![
        field(
            "Draft name",
            Field::PriceDraftName,
            s,
            app,
            ids::PRICES_DRAFT_NAME,
            "computed",
            120.0,
        ),
        button(
            "Save as draft\u{2026}",
            ids::PRICES_SAVE,
            app,
            Act::PlanPricesDraftCompute,
        ),
    ]));
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_RESULT));
    let Some(d) = compute_doc(s, &mut body) else {
        body.add_child(pending(s, COMPUTE_KEY, "computed ladder"));
        col.add_child(card("The ladder function", body));
        return;
    };
    if !d.competitors_signed {
        body.add_child(badge(
            "No competitor table is signed: computed against the seed table of 2026-10-14.",
            Tone::Warn,
        ));
    }
    let mut charts = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_CHARTS));
    for (title, light, dark) in &s.price_charts.images {
        charts.add_child(
            Dom::create_image(light.clone())
                .with_accessibility_name(title.as_str())
                .with_css(format!(
                    "width: {CHART_WIDTH}px; height: {}px; flex-shrink: 0; margin: 6px 0px; @media (prefers-color-scheme: dark) {{ display: none; }}",
                    CHART_WIDTH / 2
                )),
        );
        charts.add_child(
            Dom::create_image(dark.clone())
                .with_accessibility_name(title.as_str())
                .with_css(format!(
                    "width: {CHART_WIDTH}px; height: {}px; flex-shrink: 0; margin: 6px 0px; display: none; @media (prefers-color-scheme: dark) {{ display: flex; }}",
                    CHART_WIDTH / 2
                )),
        );
    }
    if s.price_charts.images.is_empty() {
        charts.add_child(quiet("The charts are drawn when the answer arrives."));
    }
    body.add_child(charts);
    let near = |c: &Option<Competitor>| {
        c.as_ref().map_or_else(
            || "-".to_string(),
            |c| format!("{} {} {}", c.provider, c.plan, format::eur(c.cents)),
        )
    };
    let rows = d
        .tiers
        .iter()
        .map(|r| {
            Row::texts(vec![
                size_text(r.size_gb),
                format::eur(r.month_cents),
                near(&r.competitor_month),
                format::eur(r.year_cents),
                near(&r.competitor_year),
                format!(
                    "{} / {}",
                    format::eur(r.floor_month_cents),
                    format::eur(r.floor_year_cents)
                ),
            ])
        })
        .collect();
    let cols = [
        ("Tier", 10.0),
        ("A month", 11.0),
        ("Cheapest elsewhere", 24.0),
        ("A year", 11.0),
        ("Cheapest elsewhere", 24.0),
        ("Floor", 20.0),
    ];
    body.add_child(table("prices-tiers", &cols, rows, app));
    let mut tiles = Vec::new();
    for w in &d.worst {
        if let Some(e) = &w.worst {
            tiles.push(big(
                &format!("Stage {} sold out at 100 % fill", w.stage),
                format::eur(e.sold_out_cents_month),
                format!(
                    "{} {} at {} a month per customer; {} TB usable",
                    size_text(e.size_gb),
                    e.period,
                    format::eur(e.cents_month),
                    w.usable_tb
                ),
            ));
        }
    }
    body.add_child(card_row(tiles).with_id(ids::id(ids::PRICES_WORST)));
    let rows = d
        .scenarios
        .iter()
        .map(|sc| {
            let r = &sc.result;
            Row::texts(vec![
                format!("{} {}", sc.stage, sc.label),
                format::eur(r.revenue_cents_month),
                format::eur(r.fees_cents_month + r.support_cents_month),
                format::eur(r.infra_cents_month),
                format::eur(r.profit_cents_month),
                format!(
                    "{} customers: {}",
                    r.sold_out_customers,
                    format::eur(r.sold_out_profit_cents_month)
                ),
            ])
        })
        .collect();
    let cols = [
        ("Stage", 30.0),
        ("Revenue", 12.0),
        ("Fees, support", 12.0),
        ("Infrastructure", 13.0),
        ("Profit", 12.0),
        ("Sold out, 100 % fill", 21.0),
    ];
    body.add_child(
        card(
            "What if: a month",
            table("prices-scenario", &cols, rows, app),
        )
        .with_id(ids::id(ids::PRICES_SCENARIO)),
    );
    col.add_child(card("The ladder function", body));
}

/// Bytes as people read them.
fn bytes(n: u64) -> String {
    format::bytes(i64::try_from(n).unwrap_or(i64::MAX))
}

fn size_text(gb: u32) -> String {
    if gb >= 1000 && gb.is_multiple_of(1000) {
        format!("{} TB", gb / 1000)
    } else {
        format!("{gb} GB")
    }
}

fn changes(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PRICES_CHANGES));
    if let Some(d) = show_doc(s, &mut body) {
        let rows = d
            .changes
            .iter()
            .map(|c| {
                Row::texts(vec![
                    c.id.to_string(),
                    format!("v{} \u{2192} v{}", c.from_version, c.to_version),
                    if c.tiers.is_empty() {
                        "every tier".to_string()
                    } else {
                        c.tiers.join(", ")
                    },
                    format::utc(c.announced_at),
                    format::utc(c.effective_at),
                    c.note.clone(),
                ])
            })
            .collect();
        let cols = [
            ("Change", 8.0),
            ("Moves", 14.0),
            ("Tiers", 20.0),
            ("Announced", 18.0),
            ("Effective", 18.0),
            ("Note", 22.0),
        ];
        body.add_child(table("prices-changes-table", &cols, rows, app));
    } else {
        body.add_child(pending(s, SHOW_KEY, "price changes"));
    }
    col.add_child(card("Changes for existing customers", body));
    col.add_child(form_row(vec![
        field(
            "From version",
            Field::PriceChangeFrom,
            s,
            app,
            ids::PRICES_CHANGE_FROM,
            "1",
            90.0,
        ),
        field(
            "To version",
            Field::PriceChangeTo,
            s,
            app,
            ids::PRICES_CHANGE_TO,
            "2",
            90.0,
        ),
        field(
            "Effective",
            Field::PriceChangeEffective,
            s,
            app,
            ids::PRICES_CHANGE_EFFECTIVE,
            "2026-12-20",
            120.0,
        ),
        primary(
            "Schedule\u{2026}",
            ids::PRICES_SCHEDULE,
            app,
            Act::PlanPricesSchedule,
        ),
    ]));
    col.add_child(quiet(
        "A change that costs customers more takes effect two months after its announcement at \
         the earliest; azctl refuses an earlier date. AzDrive shows it from the announcement and \
         saves the notice as a document. A recurring payment needs the customer's consent.",
    ));
}

#[cfg(test)]
#[path = "tests/prices_tests.rs"]
mod tests;
