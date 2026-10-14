//! The asset register (Anlagenverzeichnis): the servers, disks and other equipment the company
//! owns, what they cost, and how they are written off year by year.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::day::Day;
use crate::money::Cents;
use crate::skr04;

/// How an asset is written off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    OneYear,
    StraightLine,
    Immediate,
    Pool,
    Expense,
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

    #[must_use]
    pub fn as_str(self) -> &'static str {
        ""
    }

    #[must_use]
    pub fn parse(_s: &str) -> Option<Method> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disposal {
    pub day: Day,
    pub proceeds: Cents,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub supplier: String,
    pub invoice_ref: String,
    pub acquired: Day,
    pub cost: Cents,
    pub method: Method,
    pub life_months: u32,
    pub installed_in: Option<String>,
    pub disposal: Option<Disposal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub method: Method,
    pub first_month: i64,
    pub life_months: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub supplier: String,
    pub invoice_ref: String,
    pub acquired: Day,
    pub method: Method,
    pub life_months: u32,
    pub cost: Cents,
    pub opening: Cents,
    pub addition: Cents,
    pub depreciation: Cents,
    pub disposal: Cents,
    pub proceeds: Cents,
    pub closing: Cents,
    pub accumulated: Cents,
    pub disposed: Option<Day>,
    pub asset_account: &'static str,
    pub depreciation_account: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub opening: Cents,
    pub additions: Cents,
    pub depreciation: Cents,
    pub disposals: Cents,
    pub proceeds: Cents,
    pub closing: Cents,
    pub gains: Cents,
    pub losses: Cents,
    pub depreciation_by_account: BTreeMap<String, Cents>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Register {
    pub year: i64,
    pub lines: Vec<Line>,
    pub expensed: Vec<Line>,
    pub totals: Totals,
    pub findings: Vec<Finding>,
}

impl Register {
    #[must_use]
    pub fn closable(&self) -> bool {
        false
    }
}

#[must_use]
pub fn plan(a: &Asset, _all: &[Asset]) -> Plan {
    Plan {
        method: a.method,
        first_month: 0,
        life_months: 0,
    }
}

#[must_use]
pub fn register(_all: &[Asset], year: i64) -> Register {
    let _ = skr04::EQUIPMENT;
    Register {
        year,
        lines: Vec::new(),
        expensed: Vec::new(),
        totals: Totals::default(),
        findings: Vec::new(),
    }
}

#[cfg(test)]
#[path = "tests/assets_tests.rs"]
mod tests;
