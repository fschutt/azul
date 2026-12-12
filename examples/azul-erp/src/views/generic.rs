//! Rows of the database as the views read them (design section 14.4): [`GenericRecord`] is one
//! row of one table or of one registered query, `value(field)` finds a view's field in it, and
//! [`list`] asks the database for the rows of a `table` view. The view says WHICH endpoint it reads
//! (`GET /api/sales/companies`); the catalog says which registered statement reads it
//! ([`source`]); the registry says which arguments that statement takes, and only those are
//! sent, so a statement without a `limit` is not given one.
//!
//! A table view lists through a record and shows no form: [`GenericRecord`] is read only.
//!
//! The cells are made by the column's type, not by the record: an amount is minor units
//! (`INTEGER` in the registry; a real number in an amount column is major units, as a sum of an
//! old query returns it), a date is the first ten characters of the stored text, a status is its
//! code made readable.

use std::collections::BTreeSet;

pub use azul_erp_core::{GenericRecord, ListQuery};
use azul_erp_core::{DbError, ErpDb, Val};

use super::{
    rows::{Ctx, Grid, Value, ViewRecord},
    spec::{ColumnSpec, ColumnType},
    View,
};
use crate::{catalog::Catalog, model};

/// The most rows one list asks for: a page of the table. The count of the sidebar says how many
/// there are in all, and the status line says when the list shows the first ones only.
pub const PAGE_ROWS: usize = 500;

/// Where a view's rows come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The registered statement that reads them: the old query of the endpoint, else the table's
    /// generated `<table>__list`.
    pub statement: String,
    /// What the records are called: the table, else the statement.
    pub table: String,
}

/// The source of the rows `view` lists, or `None` for a view whose endpoint nothing reads.
#[must_use]
pub fn source(catalog: &Catalog, view: &View) -> Option<Source> {
    let (method, path) = view.api_path()?;
    let endpoint = catalog.endpoint(method, path)?;
    match (&endpoint.query, &endpoint.table) {
        (Some(query), table) => Some(Source {
            statement: query.clone(),
            table: table.clone().unwrap_or_else(|| query.clone()),
        }),
        (None, Some(table)) => Some(Source { statement: format!("{table}__list"), table: table.clone() }),
        (None, None) => None,
    }
}

/// The table a view's endpoint reads, the key of its count in the sidebar.
#[must_use]
pub fn table_of(catalog: &Catalog, view: &View) -> Option<String> {
    let (method, path) = view.api_path()?;
    catalog.endpoint(method, path)?.table.clone()
}

/// The field `field` of a record: its own name, the name with the dots made underscores
/// (`supplier.name` is `supplier_name`), the last part (`name`).
fn find<'a>(record: &'a GenericRecord, field: &str) -> Option<&'a Val> {
    record
        .get(field)
        .or_else(|| record.get(&field.replace('.', "_")))
        .or_else(|| field.rsplit('.').next().and_then(|last| record.get(last)))
}

/// A real number as text: no more decimals than it has, at most four.
fn real_text(r: f64) -> String {
    let text = format!("{r:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A code made readable: `IN_USE` is `In use`.
fn readable(code: &str) -> String {
    let spaced = code.replace('_', " ").to_lowercase();
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// The value of a stored value, with no column type to go by.
fn plain(value: &Val) -> Value {
    match value {
        Val::Null => Value::Empty,
        Val::Int(n) => Value::Int(*n),
        Val::Real(r) => Value::Text(real_text(*r)),
        Val::Text(t) if t.is_empty() => Value::Empty,
        Val::Text(t) => Value::Text(t.clone()),
        Val::Blob(_) => Value::Text("(binary)".to_string()),
    }
}

/// The value of a stored value in a column of this type.
fn typed(value: &Val, kind: ColumnType) -> Value {
    match (kind, value) {
        (_, Val::Null) => Value::Empty,
        (ColumnType::Currency, Val::Int(cents)) => Value::Money(*cents),
        (ColumnType::Currency, Val::Real(major)) => {
            #[allow(clippy::cast_possible_truncation)] // an amount in a column of a table
            let cents = (major * 100.0).round() as i64;
            Value::Money(cents)
        }
        (ColumnType::Date, Val::Text(t)) => {
            let day = t.get(..10).unwrap_or(t);
            model::parse_date(day).map_or_else(|| plain(value), Value::Date)
        }
        (ColumnType::Status, Val::Text(code)) if !code.is_empty() => {
            Value::Coded { code: code.clone(), label: readable(code) }
        }
        (ColumnType::Integer, Val::Text(t)) => t.trim().parse::<i64>().map_or_else(|_| plain(value), Value::Int),
        _ => plain(value),
    }
}

impl ViewRecord for GenericRecord {
    fn value(&self, field: &str, _ctx: &Ctx) -> Value {
        find(self, field).map_or(Value::Empty, plain)
    }

    fn set(&mut self, field: &str, _text: &str) -> Result<(), String> {
        Err(format!("{field}: a record read from the database is not edited here"))
    }
}

/// The cell of `record` in `column`.
#[must_use]
pub fn cell(record: &GenericRecord, column: &ColumnSpec) -> Value {
    find(record, &column.field).map_or(Value::Empty, |value| typed(value, column.kind))
}

/// The cells of a table over `records`: the ids (the record's `id`, else its place), the texts and
/// the sort values.
#[must_use]
pub fn grid(records: &[GenericRecord], columns: &[ColumnSpec]) -> Grid {
    let mut grid = Grid::default();
    for (at, record) in records.iter().enumerate() {
        let values: Vec<Value> = columns.iter().map(|c| cell(record, c)).collect();
        let id = match record.get("id") {
            Some(Val::Text(id)) => id.clone(),
            Some(Val::Int(id)) => id.to_string(),
            _ => at.to_string(),
        };
        grid.ids.push(id);
        grid.text.push(values.iter().map(Value::display).collect());
        grid.sort.push(values.iter().map(Value::sort_value).collect());
    }
    grid
}

/// The arguments a list sends to `statement`: the filters, the sort and the page of `query`, as far
/// as the statement declares them.
fn arguments<'q>(db: &dyn ErpDb, statement: &str, query: &'q ListQuery) -> Vec<(&'q str, Val)> {
    let declared: Option<BTreeSet<String>> = db
        .registry()
        .statement(statement)
        .map(|statement| statement.params.iter().map(|p| p.name.clone()).collect());
    let accepts = |name: &str| declared.as_ref().is_none_or(|names| names.contains(name));
    let mut args: Vec<(&str, Val)> = Vec::new();
    for (param, text) in &query.filters {
        if !text.is_empty() && accepts(param) {
            args.push((param.as_str(), Val::Text(text.clone())));
        }
    }
    if let Some((column, descending)) = &query.sort {
        if accepts("sort_by") {
            args.push(("sort_by", Val::Text(column.clone())));
            if accepts("sort_order") {
                args.push(("sort_order", Val::from(if *descending { "DESC" } else { "ASC" })));
            }
        }
    }
    if accepts("limit") {
        let limit = i64::try_from(query.limit.min(PAGE_ROWS)).unwrap_or(0);
        args.push(("limit", Val::Int(limit)));
    }
    if query.offset > 0 && accepts("offset") {
        args.push(("offset", Val::Int(i64::try_from(query.offset).unwrap_or(0))));
    }
    args
}

/// Whether `statement` asks for an argument that `args` lacks (the contacts of ONE company need the
/// company; a list page has none to give).
fn lacks_argument(db: &dyn ErpDb, statement: &str, args: &[(&str, Val)]) -> bool {
    db.registry().statement(statement).is_some_and(|declared| {
        declared.params.iter().any(|p| !p.optional && p.default.is_none() && !args.iter().any(|(name, _)| *name == p.name))
    })
}

/// The rows of a `table` view: the statement of its [`Source`] with the filters, the sort and the
/// page of `query`, as far as the statement takes them. A statement the registry does not have, or
/// one that asks for an argument a list page cannot give, is replaced by the `__list` of the table.
///
/// # Errors
///
/// What the database says (a statement that is not registered, an argument it does not accept,
/// more rows than the cap).
pub fn list(db: &dyn ErpDb, source: &Source, query: &ListQuery) -> Result<Vec<GenericRecord>, DbError> {
    let mut statement = source.statement.clone();
    let mut args = arguments(db, &statement, query);
    let own = format!("{}__list", source.table);
    let unusable = db.registry().statement(&statement).is_none() || lacks_argument(db, &statement, &args);
    if own != statement && unusable && db.registry().statement(&own).is_some() {
        statement = own;
        args = arguments(db, &statement, query);
    }
    let rows = db.run(&statement, &args)?;
    Ok(rows
        .rows
        .iter()
        .map(|row| GenericRecord {
            table: source.table.clone(),
            row: rows.columns.iter().cloned().zip(row.iter().cloned()).collect(),
        })
        .collect())
}

/// How many rows the table `table` has: its generated `__count`.
///
/// # Errors
///
/// What the database says.
pub fn count(db: &dyn ErpDb, table: &str) -> Result<usize, DbError> {
    let rows = db.run(&format!("{table}__count"), &[])?;
    Ok(match rows.rows.first().and_then(|row| row.first()) {
        Some(Val::Int(n)) => usize::try_from(*n).unwrap_or(0),
        _ => 0,
    })
}

#[cfg(test)]
#[path = "generic_test.rs"]
mod generic_test;
