//! What the rule tests share: the fixtures as data, and the three global invariants of design
//! section 10.1 over a [`TableMap`].
//!
//! The invariants are written over the rows, not over a database, so that they run on the fixture
//! files today and on `dump_tables(db)` once lane L1's database is built. Every test that changes
//! the books ends by calling [`invariants`] on the dump.
//!
//! lane L5: owns this file.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use azul_erp_core::scene::TableMap;
use serde_json::{Map, Value};

/// A row of a table: column name to value.
pub type Row = Map<String, Value>;

/// The folder of the fixtures of this crate.
pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// The text of the fixture file `name` (without `.json`).
pub fn fixture_text(name: &str) -> String {
    let path = fixtures_dir().join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("the fixture {} cannot be read: {e}", path.display()))
}

/// The fixture file `name` (without `.json`) as the tables of a scene.
pub fn fixture(name: &str) -> TableMap {
    serde_json::from_str(&fixture_text(name)).unwrap_or_else(|e| panic!("the fixture {name} is not a table map: {e}"))
}

/// The rows of `table`; none when the table is not there.
pub fn rows<'a>(tables: &'a TableMap, table: &str) -> &'a [Row] {
    match tables.get(table) {
        Some(found) => found.as_slice(),
        None => &[],
    }
}

/// A text column. A missing column or a null is `None`.
pub fn text<'a>(row: &'a Row, column: &str) -> Option<&'a str> {
    row.get(column).and_then(Value::as_str)
}

/// An integer column (money is minor units). A missing column or a null is `None`.
pub fn int(row: &Row, column: &str) -> Option<i64> {
    row.get(column).and_then(Value::as_i64)
}

/// A real column. A missing column or a null is `None`.
pub fn real(row: &Row, column: &str) -> Option<f64> {
    row.get(column).and_then(Value::as_f64)
}

/// G1: every POSTED entry has the same sum of debits and of credits. The list is what is wrong.
pub fn unbalanced_entries(tables: &TableMap) -> Vec<String> {
    let mut sums: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
    for line in rows(tables, "journal_lines") {
        if let Some(entry) = text(line, "journal_entry_id") {
            let sum = sums.entry(entry).or_default();
            sum.0 += int(line, "debit").unwrap_or(0);
            sum.1 += int(line, "credit").unwrap_or(0);
        }
    }
    let mut bad = Vec::new();
    for entry in rows(tables, "journal_entries") {
        if text(entry, "status") != Some("POSTED") {
            continue;
        }
        let id = text(entry, "id").unwrap_or("?");
        let (debit, credit) = sums.get(id).copied().unwrap_or((0, 0));
        if debit != credit {
            bad.push(format!("G1: the entry {id} has debit {debit} and credit {credit}"));
        }
    }
    bad
}

/// The ids of the POSTED entries.
pub fn posted_entries(tables: &TableMap) -> Vec<&str> {
    rows(tables, "journal_entries")
        .iter()
        .filter(|e| text(e, "status") == Some("POSTED"))
        .filter_map(|e| text(e, "id"))
        .collect()
}

/// The lines of the POSTED entries.
pub fn posted_lines(tables: &TableMap) -> Vec<&Row> {
    let posted = posted_entries(tables);
    rows(tables, "journal_lines")
        .iter()
        .filter(|l| text(l, "journal_entry_id").is_some_and(|e| posted.contains(&e)))
        .collect()
}

/// G2: debits minus credits over every posted line. Zero when the books are right.
pub fn trial_balance_total(tables: &TableMap) -> i64 {
    posted_lines(tables).iter().map(|l| int(l, "debit").unwrap_or(0) - int(l, "credit").unwrap_or(0)).sum()
}

/// G3: each stock level equals the signed sum of the movements of its product and warehouse (a
/// movement adds to its `to_warehouse_id` and takes from its `from_warehouse_id`). A product and
/// warehouse with movements and no level counts as a level of zero.
pub fn stock_differences(tables: &TableMap) -> Vec<String> {
    let mut sums: BTreeMap<(String, String), f64> = BTreeMap::new();
    for movement in rows(tables, "stock_movements") {
        let product = text(movement, "product_id").unwrap_or("?").to_string();
        let quantity = real(movement, "quantity").unwrap_or(0.0);
        if let Some(to) = text(movement, "to_warehouse_id") {
            *sums.entry((product.clone(), to.to_string())).or_default() += quantity;
        }
        if let Some(from) = text(movement, "from_warehouse_id") {
            *sums.entry((product, from.to_string())).or_default() -= quantity;
        }
    }
    let mut levels: BTreeMap<(String, String), f64> = BTreeMap::new();
    for level in rows(tables, "stock_levels") {
        let key = (text(level, "product_id").unwrap_or("?").to_string(), text(level, "warehouse_id").unwrap_or("?").to_string());
        levels.insert(key, real(level, "quantity_on_hand").unwrap_or(0.0));
    }
    let mut bad = Vec::new();
    let keys: std::collections::BTreeSet<&(String, String)> = sums.keys().chain(levels.keys()).collect();
    for key in keys {
        let moved = sums.get(key).copied().unwrap_or(0.0);
        let held = levels.get(key).copied().unwrap_or(0.0);
        if (moved - held).abs() > 1e-9 {
            bad.push(format!("G3: {} in {} holds {held}, the movements say {moved}", key.0, key.1));
        }
    }
    bad
}

/// The three global invariants over `tables`. The list is what is wrong; empty means the books are
/// right.
pub fn invariants(tables: &TableMap) -> Vec<String> {
    let mut bad = unbalanced_entries(tables);
    let total = trial_balance_total(tables);
    if total != 0 {
        bad.push(format!("G2: the trial balance over the posted lines is {total}, not 0"));
    }
    bad.extend(stock_differences(tables));
    bad
}

/// The tables of `base` with the rows of `overlay` added. An overlay holds new rows only, so a
/// repeated primary key is a mistake of the fixtures and is reported by the caller's own test.
pub fn with_overlay(base: &TableMap, overlay: &TableMap) -> TableMap {
    let mut out = base.clone();
    for (table, extra) in overlay {
        out.entry(table.clone()).or_default().extend(extra.iter().cloned());
    }
    out
}
