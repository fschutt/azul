//! The five asset record kinds in the database of this device (design sections 8 and 17.2).
//!
//! The asset pages keep a [`Book`] in memory, as they always did. Where it comes from changed:
//! after the sign-in the book is read out of the database ([`read_assets`], [`load_book`]), and the
//! record files of an older AzERP are moved into the database once first
//! (`azul_erp_sync::migrate_assets`). Where a change goes changed too: every write of one of the
//! five kinds goes to the database through the registered statements of the registry
//! ([`apply`]), and only after that to the record file (the dual write, until the change log
//! lands). The record files stay in step; they are never deleted by this module.
//!
//! The statements are the generated `<table>__insert`, `__update`, `__delete`, `__all` and the
//! registered `fixed_assets__get`. Money is an integer in minor units on both sides, days are
//! `YYYY-MM-DD` text, an empty optional text of the book is NULL in the database.

use std::{collections::BTreeMap, sync::Arc};

use azul_erp_core::{limits::MAX_ROWS, DbError, ErpDb, Rows, Tx, Val};
use azul_erp_sync::migrate::{self, KindCounts, MigrationReport};
use chrono::NaiveDate;
use serde_json::{Map, Value};

use crate::{
    model::{self, Asset, Category, Checkout, Location, MaintenanceEntry, MaintenanceKind, Method, Status},
    store::{self, Book, Skipped},
};

/// One record of one of the five kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Asset(Asset),
    Category(Category),
    Location(Location),
    Maintenance(MaintenanceEntry),
    Checkout(Checkout),
}

impl Item {
    /// The table the record is a row of.
    #[must_use]
    pub fn table(&self) -> &'static str {
        match self {
            Item::Asset(_) => "fixed_assets",
            Item::Category(_) => "asset_categories",
            Item::Location(_) => "asset_locations",
            Item::Maintenance(_) => "maintenance_logs",
            Item::Checkout(_) => "asset_checkouts",
        }
    }

    /// Its id.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Item::Asset(r) => &r.id,
            Item::Category(r) => &r.id,
            Item::Location(r) => &r.id,
            Item::Maintenance(r) => &r.id,
            Item::Checkout(r) => &r.id,
        }
    }

    /// The write of its record file: the key and the bytes.
    #[must_use]
    pub fn file(&self) -> (String, Vec<u8>) {
        match self {
            Item::Asset(r) => store::write_of(r),
            Item::Category(r) => store::write_of(r),
            Item::Location(r) => store::write_of(r),
            Item::Maintenance(r) => store::write_of(r),
            Item::Checkout(r) => store::write_of(r),
        }
    }
}

/// What a write does to the database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The record is there as it is now: a row is added, or the row of its id is changed.
    Put(Item),
    /// The asset, its maintenance entries and its check-outs are gone.
    DeleteAsset(String),
    /// Every record of the five kinds is gone (a first start).
    Reset,
}

// ==== Writing ====

/// A text of the book as a value: empty is NULL.
fn optional(text: &str) -> Val {
    if text.is_empty() {
        Val::Null
    } else {
        Val::Text(text.to_string())
    }
}

fn day(date: NaiveDate) -> Val {
    Val::Text(model::format_date(date))
}

fn optional_day(date: Option<NaiveDate>) -> Val {
    date.map_or(Val::Null, day)
}

/// The columns of an asset, by name, without its id and its book value.
fn asset_columns(a: &Asset) -> Vec<(&'static str, Val)> {
    vec![
        ("asset_number", Val::Text(a.number.clone())),
        ("name", Val::Text(a.name.clone())),
        ("category_id", optional(&a.category)),
        ("location_id", optional(&a.location)),
        ("serial_number", optional(&a.serial)),
        ("acquisition_date", day(a.acquired)),
        ("acquisition_cost", Val::Int(a.cost)),
        ("residual_value", Val::Int(a.residual)),
        ("useful_life_years", Val::Int(i64::from(a.life_years))),
        ("depreciation_method", Val::from(a.method.code())),
        ("declining_rate_bp", Val::Int(i64::from(a.declining_rate_bp))),
        ("status", Val::from(a.status.code())),
        ("custodian", optional(&a.custodian)),
        ("maintenance_interval_months", Val::Int(i64::from(a.maintenance_months))),
        ("disposal_date", optional_day(a.disposed)),
        (
            "disposal_amount",
            if a.disposed.is_some() || a.disposal_amount != 0 { Val::Int(a.disposal_amount) } else { Val::Null },
        ),
        ("notes", optional(&a.notes)),
    ]
}

/// The columns of the other four kinds, by name, without their id.
fn columns(item: &Item) -> Vec<(&'static str, Val)> {
    match item {
        Item::Asset(a) => asset_columns(a),
        Item::Category(c) => vec![
            ("name", Val::Text(c.name.clone())),
            ("useful_life_years", Val::Int(i64::from(c.life_years))),
            ("depreciation_method", Val::from(c.method.code())),
            ("notes", optional(&c.notes)),
        ],
        Item::Location(l) => {
            vec![("name", Val::Text(l.name.clone())), ("address", optional(&l.address)), ("notes", optional(&l.notes))]
        }
        Item::Maintenance(m) => vec![
            ("asset_id", Val::Text(m.asset.clone())),
            ("maintenance_date", day(m.date)),
            ("kind", Val::from(m.kind.code())),
            ("description", Val::Text(m.description.clone())),
            ("cost", Val::Int(m.cost)),
            ("performed_by", optional(&m.by)),
        ],
        Item::Checkout(k) => vec![
            ("asset_id", Val::Text(k.asset.clone())),
            ("custodian", Val::Text(k.custodian.clone())),
            ("checked_out", day(k.out)),
            ("due_date", optional_day(k.due)),
            ("checked_in", optional_day(k.returned)),
            ("note", optional(&k.note)),
        ],
    }
}

/// The ids in the first column of `rows`.
fn ids(rows: &Rows) -> Vec<String> {
    (0..rows.rows.len())
        .filter_map(|at| match rows.get(at, "id") {
            Some(Val::Text(id)) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// The most rows one list of the children of an asset asks for.
fn page() -> Val {
    Val::Int(i64::try_from(MAX_ROWS).unwrap_or(i64::MAX))
}

fn put(tx: &mut dyn Tx, item: &Item) -> Result<(), DbError> {
    let table = item.table();
    let id = Val::Text(item.id().to_string());
    let mut args = columns(item);
    let found = if let Item::Asset(a) = item {
        // the book value is the cost less what was depreciated in the books: it follows a change of the cost
        let row = tx.run("fixed_assets__get", &[("id", id.clone())])?;
        let books_cost = row.get(0, "acquisition_cost").cloned();
        let accumulated = match row.get(0, "accumulated_depreciation") {
            Some(Val::Int(n)) => *n,
            _ => 0,
        };
        if row.rows.is_empty() {
            args.push(("book_value", Val::Int(a.cost)));
        } else if books_cost != Some(Val::Int(a.cost)) {
            args.push(("book_value", Val::Int(a.cost.saturating_sub(accumulated))));
        }
        !row.rows.is_empty()
    } else {
        !tx.run(&format!("{table}__exists"), &[("id", id.clone())])?.rows.is_empty()
    };
    let mut all: Vec<(&str, Val)> = vec![("id", id)];
    all.extend(args);
    tx.run(&format!("{table}__{}", if found { "update" } else { "insert" }), &all)?;
    Ok(())
}

fn delete_children(tx: &mut dyn Tx, table: &str, asset: &str) -> Result<(), DbError> {
    let rows = tx.run(&format!("{table}__list"), &[("asset_id", Val::from(asset)), ("limit", page())])?;
    for id in ids(&rows) {
        tx.run(&format!("{table}__delete"), &[("id", Val::Text(id))])?;
    }
    Ok(())
}

/// The tables of the five kinds, the ones that point at others first.
pub static TABLES: [&str; 5] =
    ["asset_checkouts", "maintenance_logs", "fixed_assets", "asset_locations", "asset_categories"];

fn run_change(tx: &mut dyn Tx, change: &Change) -> Result<(), DbError> {
    match change {
        Change::Put(item) => put(tx, item),
        Change::DeleteAsset(id) => {
            delete_children(tx, "maintenance_logs", id)?;
            delete_children(tx, "asset_checkouts", id)?;
            tx.run("fixed_assets__delete", &[("id", Val::from(id.as_str()))])?;
            Ok(())
        }
        Change::Reset => {
            for table in TABLES {
                let all = tx.run(&format!("{table}__all"), &[])?;
                for id in ids(&all) {
                    tx.run(&format!("{table}__delete"), &[("id", Val::Text(id))])?;
                }
            }
            Ok(())
        }
    }
}

/// Applies `changes` in one transaction: all of them or none.
///
/// # Errors
///
/// What the database says; nothing was changed then.
pub fn apply(db: &dyn ErpDb, changes: &[Change]) -> Result<(), DbError> {
    if changes.is_empty() {
        return Ok(());
    }
    db.transaction(&mut |tx| {
        for change in changes {
            run_change(tx, change)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// [`apply`] on the stack the database engine needs, waiting for it. A local write is a matter of
/// milliseconds; the window waits for it so that the record is in the database before its file is
/// written and before the book shows it.
///
/// # Errors
///
/// A sentence without any value of a record.
pub fn write(db: &Arc<dyn ErpDb>, changes: Vec<Change>) -> Result<(), String> {
    let db = Arc::clone(db);
    crate::ui::jobs::on_engine_stack(move || apply(db.as_ref(), &changes).map_err(|e| e.to_string()))?
}

// ==== Reading ====

/// One row of a table read: its values by column name.
struct Cells<'a> {
    rows: &'a Rows,
    at: usize,
}

impl Cells<'_> {
    fn val(&self, column: &str) -> Option<&Val> {
        self.rows.get(self.at, column)
    }

    /// The text of the column, "" for NULL.
    fn text(&self, column: &str) -> String {
        match self.val(column) {
            Some(Val::Text(t)) => t.clone(),
            _ => String::new(),
        }
    }

    /// The text of a column that must have one.
    fn required(&self, column: &str) -> Result<String, String> {
        match self.val(column) {
            Some(Val::Text(t)) => Ok(t.clone()),
            _ => Err(format!("{column} has no text")),
        }
    }

    /// The whole number of the column, 0 for NULL.
    fn int(&self, column: &str) -> Result<i64, String> {
        match self.val(column) {
            None | Some(Val::Null) => Ok(0),
            Some(Val::Int(n)) => Ok(*n),
            Some(_) => Err(format!("{column} is not a whole number")),
        }
    }

    fn count(&self, column: &str) -> Result<u32, String> {
        u32::try_from(self.int(column)?).map_err(|_| format!("{column} is out of range"))
    }

    fn day(&self, column: &str) -> Result<NaiveDate, String> {
        let text = self.required(column)?;
        NaiveDate::parse_from_str(&text, model::DATE_FORMAT).map_err(|_| format!("{column} is not a day (YYYY-MM-DD)"))
    }

    fn optional_day(&self, column: &str) -> Result<Option<NaiveDate>, String> {
        match self.val(column) {
            None | Some(Val::Null) => Ok(None),
            Some(Val::Text(t)) if t.trim().is_empty() => Ok(None),
            Some(_) => self.day(column).map(Some),
        }
    }

    fn method(&self) -> Result<Method, String> {
        let code = self.text("depreciation_method");
        Method::parse(&code).ok_or_else(|| format!("the depreciation method {code} is unknown"))
    }
}

fn asset_of(c: &Cells<'_>) -> Result<Asset, String> {
    let status_code = c.text("status");
    Ok(Asset {
        id: c.required("id")?,
        number: c.required("asset_number")?,
        name: c.required("name")?,
        category: c.text("category_id"),
        location: c.text("location_id"),
        serial: c.text("serial_number"),
        acquired: c.day("acquisition_date")?,
        cost: c.int("acquisition_cost")?,
        residual: c.int("residual_value")?,
        life_years: c.count("useful_life_years")?,
        method: c.method()?,
        declining_rate_bp: c.count("declining_rate_bp")?,
        status: Status::parse(&status_code).ok_or_else(|| format!("the status {status_code} is unknown"))?,
        custodian: c.text("custodian"),
        maintenance_months: c.count("maintenance_interval_months")?,
        disposed: c.optional_day("disposal_date")?,
        disposal_amount: c.int("disposal_amount")?,
        notes: c.text("notes"),
    })
}

fn category_of(c: &Cells<'_>) -> Result<Category, String> {
    Ok(Category {
        id: c.required("id")?,
        name: c.required("name")?,
        life_years: c.count("useful_life_years")?,
        method: c.method()?,
        notes: c.text("notes"),
    })
}

fn location_of(c: &Cells<'_>) -> Result<Location, String> {
    Ok(Location { id: c.required("id")?, name: c.required("name")?, address: c.text("address"), notes: c.text("notes") })
}

fn maintenance_of(c: &Cells<'_>) -> Result<MaintenanceEntry, String> {
    let kind_code = c.text("kind");
    Ok(MaintenanceEntry {
        id: c.required("id")?,
        asset: c.required("asset_id")?,
        date: c.day("maintenance_date")?,
        kind: MaintenanceKind::parse(&kind_code).ok_or_else(|| format!("the kind {kind_code} is unknown"))?,
        description: c.text("description"),
        cost: c.int("cost")?,
        by: c.text("performed_by"),
    })
}

fn checkout_of(c: &Cells<'_>) -> Result<Checkout, String> {
    Ok(Checkout {
        id: c.required("id")?,
        asset: c.required("asset_id")?,
        custodian: c.required("custodian")?,
        out: c.day("checked_out")?,
        due: c.optional_day("due_date")?,
        returned: c.optional_day("checked_in")?,
        note: c.text("note"),
    })
}

/// The rows of one table into records: what reads is added, what does not is named.
fn read_table<R>(
    table: &str,
    rows: &Rows,
    skipped: &mut Vec<Skipped>,
    convert: fn(&Cells<'_>) -> Result<R, String>,
) -> Vec<R> {
    let mut out = Vec::with_capacity(rows.rows.len());
    for at in 0..rows.rows.len() {
        let cells = Cells { rows, at };
        match convert(&cells) {
            Ok(record) => out.push(record),
            Err(reason) => skipped.push(Skipped { key: format!("{table}/{}", cells.text("id")), reason }),
        }
    }
    out
}

/// A book of the rows of the five tables, by table name (a table that is not there is empty).
fn book_of(tables: &BTreeMap<&str, Rows>) -> (Book, Vec<Skipped>) {
    let empty = Rows::default();
    let rows = |table: &str| tables.get(table).unwrap_or(&empty);
    let mut skipped = Vec::new();
    let mut book = Book {
        assets: read_table("fixed_assets", rows("fixed_assets"), &mut skipped, asset_of),
        categories: read_table("asset_categories", rows("asset_categories"), &mut skipped, category_of),
        locations: read_table("asset_locations", rows("asset_locations"), &mut skipped, location_of),
        maintenance: read_table("maintenance_logs", rows("maintenance_logs"), &mut skipped, maintenance_of),
        checkouts: read_table("asset_checkouts", rows("asset_checkouts"), &mut skipped, checkout_of),
    };
    book.sort();
    (book, skipped)
}

/// Every record of the five kinds in the database, as a book. A row that cannot be read (a status
/// no AzERP writes, a day that is none) is left out and named.
///
/// # Errors
///
/// What the database says: more rows than the cap of a query is a [`DbError::TooManyRows`].
pub fn load_book(db: &dyn ErpDb) -> Result<(Book, Vec<Skipped>), DbError> {
    let mut tables: BTreeMap<&str, Rows> = BTreeMap::new();
    for table in TABLES {
        tables.insert(table, db.run(&format!("{table}__all"), &[])?);
    }
    Ok(book_of(&tables))
}

/// A table of a scene as rows: the columns that any row names, a value that a row leaves out is NULL.
fn rows_of_json(list: &[Map<String, Value>]) -> Result<Rows, String> {
    let mut columns: Vec<String> = Vec::new();
    for row in list {
        for column in row.keys() {
            if !columns.contains(column) {
                columns.push(column.clone());
            }
        }
    }
    let mut out = Rows { columns, rows: Vec::with_capacity(list.len()) };
    for row in list {
        let mut values = Vec::with_capacity(out.columns.len());
        for column in &out.columns {
            values.push(match row.get(column) {
                Some(value) => Val::from_json(value).map_err(|why| format!("{column}: {why}"))?,
                None => Val::Null,
            });
        }
        out.rows.push(values);
    }
    Ok(out)
}

/// The asset records of the packed fixture (Mustermann GmbH), as a book: the same rows
/// `azul_erp_sync::migrate::load_sample` puts into the database.
///
/// # Errors
///
/// A sentence when the packed text is no table map or a row has a value no record can hold.
pub fn fixture_book() -> Result<Book, String> {
    let all: azul_erp_core::TableMap =
        serde_json::from_str(azul_erp_core::fixtures::MUSTERMANN_JSON).map_err(|e| format!("the sample: {e}"))?;
    let mut tables: BTreeMap<&str, Rows> = BTreeMap::new();
    for table in TABLES {
        if let Some(list) = all.get(table) {
            tables.insert(table, rows_of_json(list).map_err(|why| format!("the sample, {table}: {why}"))?);
        }
    }
    let (book, skipped) = book_of(&tables);
    match skipped.first() {
        Some(first) => Err(format!("the sample, {}: {}", first.key, first.reason)),
        None => Ok(book),
    }
}

// ==== The first read ====

/// What the first read of the database found.
pub struct AssetsRead {
    /// The records.
    pub book: Book,
    /// The rows that could not be read.
    pub skipped: Vec<Skipped>,
    /// What moving the old record files into the database did, when there were files.
    pub migration: Option<MigrationReport>,
    /// What the sample put into the database, when it was asked for and the database held no asset.
    pub sampled: Option<KindCounts>,
}

/// The first read after the sign-in: the record files of an older AzERP are moved into a database
/// that holds no asset (`files`, the files under `erp/`), the sample register is put in when it was
/// asked for (`sample`) and the database still holds no asset, then the records are read.
///
/// # Errors
///
/// A sentence: the database failed, or a file is not what the migration reads.
pub fn read_assets(db: &dyn ErpDb, files: &[(String, Vec<u8>)], sample: bool) -> Result<AssetsRead, String> {
    let migration = if files.is_empty() { None } else { Some(migrate::migrate_assets(db, files).map_err(|e| e.to_string())?) };
    let sampled = if sample {
        let done = migrate::load_sample(db, azul_erp_core::fixtures::MUSTERMANN_JSON).map_err(|e| e.to_string())?;
        done.ran.then_some(done.counts)
    } else {
        None
    };
    let (book, skipped) = load_book(db).map_err(|e| e.to_string())?;
    Ok(AssetsRead { book, skipped, migration, sampled })
}

/// The sample register (the asset part of the fixture) put into the database of an empty register,
/// on the stack the engine needs; the records as a book afterwards.
///
/// # Errors
///
/// A sentence: the database failed, or it holds an asset already.
pub fn put_sample(db: &Arc<dyn ErpDb>) -> Result<Book, String> {
    let db = Arc::clone(db);
    crate::ui::jobs::on_engine_stack(move || {
        let done = migrate::load_sample(db.as_ref(), azul_erp_core::fixtures::MUSTERMANN_JSON).map_err(|e| e.to_string())?;
        if !done.ran {
            return Err(String::from("the database holds assets already"));
        }
        load_book(db.as_ref()).map(|(book, _)| book).map_err(|e| e.to_string())
    })?
}

#[cfg(test)]
#[path = "asset_db_test.rs"]
mod asset_db_test;
