//! The asset register (Anlagenverzeichnis): the servers, disks and other equipment the company
//! owns, what they cost, and how they are written off year by year.
//!
//! The register is the "Bestandsverzeichnis" of R 5.4 EStR and, for the assets over EUR 250, the
//! list of low-value assets § 6 (2) Satz 4 EStG asks for. Every amount is net: the input VAT is
//! not part of an asset's cost (§ 9b EStG). Fiscal years are calendar years.
//!
//! The methods:
//! - **straight-line** over the useful life in months, from the month of purchase (that month counts
//!   in full, § 7 (1) Satz 4 EStG) to the month it leaves;
//! - **one-year**: computer hardware with the one-year life of the BMF letter of 2022-02-22 (IV C 3 -
//!   S 2190/21/10002 :025, BStBl I 2022 S. 187), written off in full in the year of purchase, which
//!   that letter does not object to. It covers computers, workstations, docking stations, external
//!   storage and data processing devices ("Small-Scale-Server" as Regulation (EU) 617/2013 defines
//!   them: desktop components in a desktop form factor) and peripherals. Rack servers are most
//!   likely not covered, so the register warns when a server uses it;
//! - **immediate**: a low-value asset up to EUR 800 net (§ 6 (2) EStG), usable on its own;
//! - **pool**: the Sammelposten of § 6 (2a) EStG, over EUR 250 and up to EUR 1,000, a fifth a
//!   year for five years whatever the month, untouched by a disposal;
//! - **expense**: not an asset at all - a replacement part (a disk for a dead one) is a repair;
//! - **none**: rented, so the rent is a running cost and nothing is written off.
//!
//! A disk built into a server the company owns is part of that server: it follows the server's
//! method, over what is left of the server's life (a subsequent cost of the server).
//!
//! Whatever is doubtful about a record becomes a finding: an error stops the year from closing,
//! a warning asks the operator to check a legal point.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::day::Day;
use crate::money::{self, Cents};
use crate::skr04;

/// The most a low-value asset may cost, net (§ 6 (2) Satz 1 EStG).
pub const GWG_MAX: Cents = 80_000;
/// A low-value asset above this goes into the register with its day and cost (§ 6 (2) Satz 4
/// EStG); the pool starts above it too (§ 6 (2a) Satz 1 EStG).
pub const GWG_LIST_ABOVE: Cents = 25_000;
/// The most a pooled asset may cost, net (§ 6 (2a) Satz 1 EStG).
pub const POOL_MAX: Cents = 100_000;
/// The years a pool is written off over (§ 6 (2a) Satz 2 EStG).
pub const POOL_YEARS: i64 = 5;
/// The life the register suggests for a rack server that the one-year life does not cover: the
/// three years the AfA table gave computers before 2021 (item 6.14.3.2). A point to verify.
pub const SERVER_LIFE_MONTHS: u32 = 36;

/// How an asset is written off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    /// Computer hardware: the one-year life of the BMF letter of 2022, in full in its year.
    OneYear,
    /// Linear over `life_months` from the month of purchase.
    StraightLine,
    /// A low-value asset, written off in the year of purchase.
    Immediate,
    /// The Sammelposten: a fifth a year for five years.
    Pool,
    /// A repair or replacement part: a cost of its year, never an asset.
    Expense,
    /// Rented: not owned, nothing written off.
    Rented,
}

impl Method {
    pub const ALL: [Method; 6] = [
        Method::OneYear,
        Method::StraightLine,
        Method::Immediate,
        Method::Pool,
        Method::Expense,
        Method::Rented,
    ];

    /// The word the inventory and the documents use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Method::OneYear => "one-year",
            Method::StraightLine => "straight-line",
            Method::Immediate => "immediate",
            Method::Pool => "pool",
            Method::Expense => "expense",
            Method::Rented => "none",
        }
    }

    /// The inventory's word, or one of its German and English aliases; an empty word is a rented
    /// server (the inventory leaves it empty when there is nothing to write off).
    #[must_use]
    pub fn parse(s: &str) -> Option<Method> {
        let w = s.trim().to_ascii_lowercase().replace('_', "-");
        Some(match w.as_str() {
            "one-year" | "bmf-2022" | "computer-hardware" => Method::OneYear,
            "straight-line" | "linear" | "linear-afa" => Method::StraightLine,
            "immediate" | "gwg" | "low-value" => Method::Immediate,
            "pool" | "sammelposten" => Method::Pool,
            "expense" | "repair" | "maintenance" => Method::Expense,
            "none" | "rented" | "" => Method::Rented,
            _ => return None,
        })
    }
}

/// How an asset left the company.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disposal {
    /// The day it was sold, scrapped or given away; it is written off through that month.
    pub day: Day,
    /// What a buyer paid, net (the VAT on a sale is booked on top); 0 when scrapped.
    pub proceeds: Cents,
    /// Why, for the books ("failed SMART, sold for parts"); never a buyer's name.
    pub reason: String,
}

/// One owned thing, as the books need it (built from the sealed `assets` row and its invoice).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// The `assets` row's id: what the register, the bookings and the export refer to.
    pub id: String,
    /// `server`, `disk` or `other`: the legal warnings depend on it.
    pub kind: String,
    /// What it is ("Dell T640", "16 TB HDD"), without a serial: the register is exported.
    pub label: String,
    /// Who sold it (a company; a private seller is "private seller" plus the order number).
    pub supplier: String,
    /// The supplier's invoice number, the export's Belegfeld.
    pub invoice_ref: String,
    /// The day of purchase (delivery), when it starts being written off.
    pub acquired: Day,
    /// What it cost, net, in cents.
    pub cost: Cents,
    /// How it is written off (a disk built into a server follows the server, see [`plan`]).
    pub method: Method,
    /// The useful life for straight-line, in months; 0 for the other methods.
    pub life_months: u32,
    /// The owned server a disk is built into: its asset id.
    pub installed_in: Option<String>,
    /// How it left, if it has.
    pub disposal: Option<Disposal>,
}

/// The schedule an asset follows: its own, or its server's for a disk built into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub method: Method,
    /// The month it starts being written off, as `year * 12 + month - 1`.
    pub first_month: i64,
    /// Months for straight-line (12 for one-year, 60 for the pool, 0 otherwise).
    pub life_months: u32,
}

/// One asset in one year of the register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub supplier: String,
    pub invoice_ref: String,
    pub acquired: Day,
    /// The method it follows this year (its server's for a built-in disk).
    pub method: Method,
    /// The months it is written off over (straight-line), 0 otherwise.
    pub life_months: u32,
    /// The server a built-in disk belongs to.
    pub installed_in: Option<String>,
    pub cost: Cents,
    /// The book value at the start of the year (0 in the year of purchase).
    pub opening: Cents,
    /// The cost, in the year of purchase.
    pub addition: Cents,
    /// The year's write-off (AfA).
    pub depreciation: Cents,
    /// The book value that left with a disposal this year.
    pub disposal: Cents,
    /// What a disposal this year brought, net.
    pub proceeds: Cents,
    /// The book value at the end of the year.
    pub closing: Cents,
    /// The write-offs so far, this year's included.
    pub accumulated: Cents,
    pub disposed: Option<Day>,
    /// Where it stands in the balance sheet (SKR 04).
    pub asset_account: &'static str,
    /// Where its write-off is booked (SKR 04).
    pub depreciation_account: &'static str,
}

/// How bad a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The record is wrong: the asset is not written off and the year cannot close.
    Error,
    /// A legal point to check; the numbers follow the record.
    Warn,
}

/// Something about a record the operator must look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The asset's id.
    pub id: String,
    pub severity: Severity,
    pub text: String,
}

/// The year's sums over the register's lines (the expensed parts are not in them).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub opening: Cents,
    pub additions: Cents,
    pub depreciation: Cents,
    pub disposals: Cents,
    pub proceeds: Cents,
    pub closing: Cents,
    /// Proceeds above the book value that left (a pooled asset's proceeds are all gain).
    pub gains: Cents,
    /// Book value that left above its proceeds.
    pub losses: Cents,
    /// The write-off per SKR 04 account, for the bookings.
    pub depreciation_by_account: BTreeMap<String, Cents>,
}

/// The register of one fiscal year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Register {
    pub year: i64,
    /// The assets owned in the year, by day of purchase.
    pub lines: Vec<Line>,
    /// Repairs and replacement parts bought in the year: costs, listed so nothing is lost.
    pub expensed: Vec<Line>,
    pub totals: Totals,
    pub findings: Vec<Finding>,
}

impl Register {
    /// Whether the year may close: no record is in error.
    #[must_use]
    pub fn closable(&self) -> bool {
        !self.findings.iter().any(|f| f.severity == Severity::Error)
    }
}

/// `year * 12 + month - 1`.
fn month_index(day: Day) -> i64 {
    let (y, m, _) = day.ymd();
    y * 12 + i64::from(m) - 1
}

/// The months a method of its own spans.
fn own_life(a: &Asset) -> u32 {
    match a.method {
        Method::StraightLine => a.life_months,
        Method::OneYear => 12,
        Method::Pool => 60,
        Method::Immediate | Method::Expense | Method::Rented => 0,
    }
}

/// The schedule `a` follows. A disk built into a server the company owns takes the server's
/// method; on straight-line it runs to the end of the server's life (at least a month).
#[must_use]
pub fn plan(a: &Asset, all: &[Asset]) -> Plan {
    let own = Plan {
        method: a.method,
        first_month: month_index(a.acquired),
        life_months: own_life(a),
    };
    let Some(server_id) = a.installed_in.as_deref() else {
        return own;
    };
    let Some(server) = all.iter().find(|s| s.id == server_id && s.id != a.id) else {
        return own;
    };
    match server.method {
        Method::OneYear => Plan {
            method: Method::OneYear,
            life_months: 12,
            ..own
        },
        Method::StraightLine if server.life_months > 0 => {
            let end = month_index(server.acquired) + i64::from(server.life_months);
            let left = (end - own.first_month).max(1);
            Plan {
                method: Method::StraightLine,
                life_months: u32::try_from(left).unwrap_or(u32::MAX),
                ..own
            }
        }
        _ => own,
    }
}

/// What has been written off by the end of month `through` (`year * 12 + month - 1`), ignoring
/// a disposal. One-year, immediate and expense take everything in the first year; the pool a
/// fifth per year begun.
fn accumulated_by(cost: Cents, p: &Plan, through: i64) -> Cents {
    if through < p.first_month {
        return 0;
    }
    let first_year = p.first_month.div_euclid(12);
    let year = through.div_euclid(12);
    let share = |num: i64, den: i64| {
        money::div_round(i128::from(cost) * i128::from(num), i128::from(den)) as Cents
    };
    match p.method {
        Method::OneYear | Method::Immediate | Method::Expense => cost,
        Method::Pool => share((year - first_year + 1).min(POOL_YEARS), POOL_YEARS),
        Method::StraightLine if p.life_months > 0 => {
            let life = i64::from(p.life_months);
            share((through - p.first_month + 1).min(life), life)
        }
        Method::StraightLine | Method::Rented => 0,
    }
}

/// The record's own errors and warnings (the year-wide rule is in [`register`]).
fn check(a: &Asset, p: &Plan, all: &[Asset]) -> Vec<Finding> {
    let mut out = Vec::new();
    if p.method == Method::Rented {
        return out;
    }
    let mut error = |text: String| {
        out.push(Finding {
            id: a.id.clone(),
            severity: Severity::Error,
            text,
        })
    };
    if a.cost <= 0 {
        error("no cost: an owned asset needs its net purchase price".into());
    }
    if let Some(d) = &a.disposal {
        if d.day < a.acquired {
            error(format!(
                "it left on {} before it was bought on {}",
                d.day, a.acquired
            ));
        }
        if d.proceeds < 0 {
            error("negative proceeds: a scrapped asset brings 0".into());
        }
    }
    match p.method {
        Method::StraightLine if p.life_months == 0 => {
            error("straight-line needs a useful life in months".into());
        }
        Method::Immediate if a.cost > GWG_MAX => error(format!(
            "a low-value asset costs at most EUR 800 net (§ 6 (2) EStG); this one costs EUR {}: \
             straight-line over its useful life, or the one-year life if it is computer hardware",
            money::euros(a.cost)
        )),
        Method::Pool if a.cost <= GWG_LIST_ABOVE || a.cost > POOL_MAX => error(format!(
            "the pool takes assets over EUR 250 and up to EUR 1,000 net (§ 6 (2a) EStG); this one \
             costs EUR {}",
            money::euros(a.cost)
        )),
        _ => {}
    }
    let mut warn = |text: String| {
        out.push(Finding {
            id: a.id.clone(),
            severity: Severity::Warn,
            text,
        })
    };
    if p.method == Method::Immediate && a.kind == "disk" {
        warn(
            "a disk built into a server can only be used with it (§ 6 (2) Satz 2 EStG), so it is \
             no low-value asset of its own: book it with its server (installed in), or as a repair \
             when it replaces a failed disk (expense); an external disk would qualify"
                .into(),
        );
    }
    if p.method == Method::OneYear && a.kind == "server" {
        warn(format!(
            "the one-year life (BMF letter of 2022-02-22) covers servers only as Small-Scale-Servers \
             (desktop components in a desktop form factor, Regulation (EU) 617/2013); a rack server \
             is most likely written off straight-line, {SERVER_LIFE_MONTHS} months suggested: verify"
        ));
    }
    if let Some(server) = a.installed_in.as_deref() {
        if !all.iter().any(|s| s.id == server && s.id != a.id) {
            warn(format!(
                "built into {server}, which is not in the register: it is written off on its own"
            ));
        }
    }
    out
}

/// Whether `a` belongs in year `year`'s register.
fn listed(a: &Asset, p: &Plan, valid: bool, year: i64) -> bool {
    let first_year = p.first_month.div_euclid(12);
    if year < first_year {
        return false;
    }
    match p.method {
        Method::Rented | Method::Expense => false,
        Method::Pool if valid => year < first_year + POOL_YEARS,
        Method::Immediate if valid => year == first_year,
        _ => a.disposal.as_ref().is_none_or(|d| d.day.year() >= year),
    }
}

fn accounts(p: &Plan) -> (&'static str, &'static str) {
    match p.method {
        Method::Immediate => (skr04::GWG, skr04::DEPRECIATION_GWG),
        Method::Pool => (skr04::POOL, skr04::DEPRECIATION_POOL),
        Method::Expense => ("", skr04::REPAIRS),
        Method::OneYear | Method::StraightLine | Method::Rented => {
            (skr04::EQUIPMENT, skr04::DEPRECIATION)
        }
    }
}

/// The line of `a` in `year`; `valid` false means the record is in error and nothing is written
/// off until it is corrected.
fn line(a: &Asset, p: &Plan, valid: bool, year: i64) -> Line {
    let first_year = p.first_month.div_euclid(12);
    let acc = |through: i64| {
        if valid {
            accumulated_by(a.cost, p, through)
        } else {
            0
        }
    };
    let prev = if year > first_year {
        acc(year * 12 - 1)
    } else {
        0
    };
    let new = year == first_year;
    let leaves = a.disposal.as_ref().filter(|d| d.day.year() == year);
    let pooled = p.method == Method::Pool && valid;
    let now = match leaves {
        Some(d) if !pooled => acc(month_index(d.day)),
        _ => acc(year * 12 + 11),
    };
    let book = a.cost - now;
    let (disposal, closing) = match leaves {
        Some(_) if !pooled => (book, 0),
        _ => (0, book),
    };
    let (asset_account, depreciation_account) = accounts(p);
    Line {
        id: a.id.clone(),
        kind: a.kind.clone(),
        label: a.label.clone(),
        supplier: a.supplier.clone(),
        invoice_ref: a.invoice_ref.clone(),
        acquired: a.acquired,
        method: p.method,
        life_months: if p.method == Method::StraightLine {
            p.life_months
        } else {
            0
        },
        installed_in: a.installed_in.clone(),
        cost: a.cost,
        opening: if new { 0 } else { a.cost - prev },
        addition: if new { a.cost } else { 0 },
        depreciation: now - prev,
        disposal,
        proceeds: leaves.map_or(0, |d| d.proceeds),
        closing,
        accumulated: now,
        disposed: a.disposal.as_ref().map(|d| d.day),
        asset_account,
        depreciation_account,
    }
}

/// The register of `year` over every asset the company has had.
#[must_use]
pub fn register(all: &[Asset], year: i64) -> Register {
    let mut lines = Vec::new();
    let mut expensed = Vec::new();
    let mut findings = Vec::new();
    for a in all {
        let p = plan(a, all);
        let mine = check(a, &p, all);
        let valid = !mine.iter().any(|f| f.severity == Severity::Error);
        let first_year = p.first_month.div_euclid(12);
        let relevant = match p.method {
            Method::Expense => year == first_year,
            _ => listed(a, &p, valid, year),
        };
        if !relevant {
            continue;
        }
        findings.extend(mine);
        if p.method == Method::Expense {
            expensed.push(line(a, &p, valid, year));
        } else {
            lines.push(line(a, &p, valid, year));
        }
    }
    findings.extend(mixed_pool(all, year));
    lines.sort_by(|x, y| (x.acquired, &x.id).cmp(&(y.acquired, &y.id)));
    expensed.sort_by(|x, y| (x.acquired, &x.id).cmp(&(y.acquired, &y.id)));
    let totals = totals_of(&lines);
    Register {
        year,
        lines,
        expensed,
        totals,
        findings,
    }
}

/// § 6 (2a) Satz 5 EStG: in one fiscal year, every asset over EUR 250 and up to EUR 800 goes
/// either into the pool or is written off at once - not some each way.
fn mixed_pool(all: &[Asset], year: i64) -> Option<Finding> {
    let mut immediate = None;
    let mut pooled = None;
    for a in all {
        let p = plan(a, all);
        if a.acquired.year() != year || a.cost <= GWG_LIST_ABOVE || a.cost > GWG_MAX {
            continue;
        }
        match p.method {
            Method::Immediate => immediate = immediate.or(Some(a.id.clone())),
            Method::Pool => pooled = pooled.or(Some(a.id.clone())),
            _ => {}
        }
    }
    let (Some(g), Some(id)) = (immediate, pooled) else {
        return None;
    };
    Some(Finding {
        id,
        severity: Severity::Error,
        text: format!(
            "{year} writes {g} off at once but pools this one: § 6 (2a) Satz 5 EStG makes the \
             choice for every asset over EUR 250 and up to EUR 800 of a fiscal year - pool them \
             all, or none"
        ),
    })
}

fn totals_of(lines: &[Line]) -> Totals {
    let mut t = Totals::default();
    for l in lines {
        t.opening += l.opening;
        t.additions += l.addition;
        t.depreciation += l.depreciation;
        t.disposals += l.disposal;
        t.proceeds += l.proceeds;
        t.closing += l.closing;
        if l.depreciation != 0 {
            *t.depreciation_by_account
                .entry(l.depreciation_account.to_string())
                .or_default() += l.depreciation;
        }
        let left = l.disposal != 0 || l.proceeds != 0;
        if left {
            let diff = l.proceeds - l.disposal;
            if diff >= 0 {
                t.gains += diff;
            } else {
                t.losses -= diff;
            }
        }
    }
    t
}

#[cfg(test)]
#[path = "tests/assets_tests.rs"]
mod tests;
