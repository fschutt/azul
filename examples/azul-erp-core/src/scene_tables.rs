//! The tables of a scene, loaded into a database and dumped out of one.
//!
//! Fixtures and scenes both carry tables in the form [`TableMap`]: for each table, its rows as
//! JSON objects. [`load_tables`] checks them against the registry (an unknown table or column
//! fails with its name, a value of the wrong type fails with the table, the row and the column) and
//! writes them in one transaction. [`dump_tables`] reads every table back, so a scene is the
//! database row for row.
//!
//! The rows are written through the registry's generated `<table>__insert` statements, tables in
//! the order of their foreign keys. A row that points at a row that is not written yet (a row of the
//! same table, or a table in a foreign key cycle such as employees and users) is written with that
//! column left empty and patched with `<table>__update` after the rows it points at are there.
//!
//! The signatures are the contract of design section 14.5.
//!
//! lane L1: owns this file. Lane L5 uses both functions for the fixtures and never edits it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};

use crate::db::{DbError, ErpDb, Val};
use crate::error::ErpError;
use crate::registry::{ColType, ColumnDef, Registry, TableDef};
use crate::scene::TableMap;

/// Why the tables of a scene were not loaded or dumped.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneError {
    /// The scene names a table the registry does not have.
    UnknownTable(String),
    /// A row names a column the table does not have.
    UnknownColumn {
        /// The table.
        table: String,
        /// The column.
        column: String,
    },
    /// A value is of the wrong type: the table, the row number (from 0) and the column.
    WrongType {
        /// The table.
        table: String,
        /// The row number, from 0.
        row: usize,
        /// The column.
        column: String,
        /// What is wrong, without the value.
        why: String,
    },
    /// The database refused.
    Db(DbError),
    /// The function is not built yet.
    NotBuilt(ErpError),
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTable(table) => write!(f, "the scene has a table the registry does not know: {table}"),
            Self::UnknownColumn { table, column } => {
                write!(f, "the table {table} has no column {column}")
            }
            Self::WrongType { table, row, column, why } => {
                write!(f, "{table}, row {row}, column {column}: {why}")
            }
            Self::Db(error) => write!(f, "{error}"),
            Self::NotBuilt(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SceneError {}

impl From<DbError> for SceneError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

impl From<ErpError> for SceneError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

/// One statement of the load: the name, and the arguments in the form the database takes.
struct Op {
    statement: String,
    args: Vec<(String, Val)>,
}

fn wrong(table: &str, row: usize, column: &str, why: &str) -> SceneError {
    SceneError::WrongType { table: table.to_string(), row, column: column.to_string(), why: why.to_string() }
}

/// Whether `value` fits the column, as the sentence of the reason when it does not.
fn fits(column: &ColumnDef, value: &Val) -> Result<(), &'static str> {
    match (column.ty, value) {
        (_, Val::Null) => {
            if column.not_null && column.default.is_none() {
                Err("the column is NOT NULL and has no default: a value is needed")
            } else {
                Ok(())
            }
        }
        (_, Val::Blob(_)) => Err("bytes are not accepted here"),
        (ColType::Text, Val::Text(_)) | (ColType::Integer | ColType::Money, Val::Int(_)) | (ColType::Real, Val::Int(_) | Val::Real(_)) => Ok(()),
        (ColType::Text, _) => Err("a text is needed"),
        (ColType::Integer, _) => Err("a whole number is needed"),
        (ColType::Money, _) => Err("an amount is a whole number of minor units (cents)"),
        (ColType::Real, _) => Err("a number is needed"),
    }
}

/// One checked row: its table, the arguments, and the column values by name.
struct Row<'a> {
    table: &'a TableDef,
    args: BTreeMap<String, Val>,
}

fn check<'a>(registry: &'a Registry, tables: &TableMap) -> Result<Vec<Row<'a>>, SceneError> {
    let mut out = Vec::new();
    for (name, rows) in tables {
        let table = registry.table(name).ok_or_else(|| SceneError::UnknownTable(name.clone()))?;
        for (index, row) in rows.iter().enumerate() {
            let mut args: BTreeMap<String, Val> = BTreeMap::new();
            for (column, value) in row {
                let def = table
                    .columns
                    .iter()
                    .find(|c| c.name == *column)
                    .ok_or_else(|| SceneError::UnknownColumn { table: name.clone(), column: column.clone() })?;
                let val = Val::from_json(value).map_err(|why| wrong(name, index, column, &why))?;
                fits(def, &val).map_err(|why| wrong(name, index, column, why))?;
                args.insert(column.clone(), val);
            }
            for def in &table.columns {
                let given = args.get(&def.name).is_some_and(|v| *v != Val::Null);
                if !given && def.not_null && def.default.is_none() {
                    return Err(wrong(name, index, &def.name, "the column is NOT NULL and has no default: a value is needed"));
                }
            }
            out.push(Row { table, args });
        }
    }
    Ok(out)
}

fn key_of(value: &Val) -> String {
    format!("{value:?}")
}

/// The statements that write the rows: inserts in an order that satisfies the foreign keys, then
/// the patches for the columns that had to wait.
fn plan(registry: &Registry, rows: Vec<Row<'_>>) -> Vec<Op> {
    // The values of every foreign key target column that the scene has, and the ones written so far.
    let mut targets: BTreeSet<(String, String)> = BTreeSet::new();
    for (_, _, target, target_column) in registry.foreign_keys() {
        targets.insert((target, target_column));
    }
    let mut in_scene: BTreeSet<(String, String, String)> = BTreeSet::new();
    for row in &rows {
        for (table, column) in &targets {
            if *table == row.table.name {
                if let Some(value) = row.args.get(column) {
                    in_scene.insert((table.clone(), column.clone(), key_of(value)));
                }
            }
        }
    }
    let mut done: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut by_table: BTreeMap<&str, Vec<Row<'_>>> = BTreeMap::new();
    for row in rows {
        by_table.entry(row.table.name.as_str()).or_default().push(row);
    }
    let mut inserts = Vec::new();
    let mut patches = Vec::new();
    for name in registry.create_order() {
        let Some(mut pending) = by_table.remove(name.as_str()) else { continue };
        loop {
            let mut waiting = Vec::new();
            let mut progress = false;
            for row in pending {
                let blocked = blocked_columns(&row, &in_scene, &done);
                if blocked.is_empty() {
                    mark(&row, &targets, &mut done);
                    inserts.push(insert_op(&row, &[]));
                    progress = true;
                } else {
                    waiting.push(row);
                }
            }
            pending = waiting;
            if pending.is_empty() {
                break;
            }
            if !progress {
                // A cycle: write the rows with the blocked columns left empty, patch them later.
                for row in pending {
                    let blocked = blocked_columns(&row, &in_scene, &done);
                    mark(&row, &targets, &mut done);
                    inserts.push(insert_op(&row, &blocked));
                    patches.push(patch_op(&row, &blocked));
                }
                break;
            }
        }
    }
    inserts.extend(patches);
    inserts
}

/// The foreign key columns of `row` whose target row is in the scene and not written yet.
fn blocked_columns(row: &Row<'_>, in_scene: &BTreeSet<(String, String, String)>, done: &BTreeSet<(String, String, String)>) -> Vec<String> {
    let mut out = Vec::new();
    for column in &row.table.columns {
        let Some((target, target_column)) = &column.fk else { continue };
        let Some(value) = row.args.get(&column.name).filter(|v| **v != Val::Null) else { continue };
        let key = (target.clone(), target_column.clone(), key_of(value));
        if in_scene.contains(&key) && !done.contains(&key) {
            out.push(column.name.clone());
        }
    }
    out
}

/// Records the target column values of a written row.
fn mark(row: &Row<'_>, targets: &BTreeSet<(String, String)>, done: &mut BTreeSet<(String, String, String)>) {
    for (table, column) in targets {
        if *table == row.table.name {
            if let Some(value) = row.args.get(column) {
                done.insert((table.clone(), column.clone(), key_of(value)));
            }
        }
    }
}

fn insert_op(row: &Row<'_>, left_out: &[String]) -> Op {
    let args = row.args.iter().filter(|(column, _)| !left_out.contains(column)).map(|(c, v)| (c.clone(), v.clone())).collect();
    Op { statement: format!("{}__insert", row.table.name), args }
}

fn patch_op(row: &Row<'_>, blocked: &[String]) -> Op {
    let mut args: Vec<(String, Val)> = Vec::new();
    for key in &row.table.pk {
        if let Some(value) = row.args.get(key) {
            args.push((key.clone(), value.clone()));
        }
    }
    for column in blocked {
        if let Some(value) = row.args.get(column) {
            args.push((column.clone(), value.clone()));
        }
    }
    // The update touches updated_at; the row keeps the value it came with.
    if let Some(value) = row.args.get("updated_at") {
        args.push(("updated_at".to_string(), value.clone()));
    }
    Op { statement: format!("{}__update", row.table.name), args }
}

/// Writes `tables` into `db`, in one transaction: all of them or none.
///
/// An unknown table, an unknown column and a value of the wrong type are named before anything is
/// written. A row that leaves out a NOT NULL column without a default is refused too.
///
/// lane L1
///
/// # Errors
///
/// [`SceneError::UnknownTable`], [`SceneError::UnknownColumn`], [`SceneError::WrongType`], or what
/// the database says ([`SceneError::Db`]): a foreign key that points at nothing, a duplicate key.
pub fn load_tables(db: &dyn ErpDb, tables: &TableMap) -> Result<(), SceneError> {
    let registry = db.registry();
    let rows = check(registry, tables)?;
    let ops = plan(registry, rows);
    if ops.is_empty() {
        return Ok(());
    }
    for op in &ops {
        if registry.statement(&op.statement).is_none() {
            return Err(DbError::UnknownStatement(op.statement.clone()).into());
        }
    }
    db.transaction(&mut |tx| {
        for op in &ops {
            let args: Vec<(&str, Val)> = op.args.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            tx.run(&op.statement, &args)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Reads every table of `db` back into the form of a scene: the tables that have rows, every
/// column, the rows in primary key order. A NULL is `null`, a real is a float.
///
/// The design (section 14.5) writes the return type as `BTreeMap<..>`. A read can fail, so it is a
/// `Result` here.
///
/// lane L1
///
/// # Errors
///
/// What the database says: a table with more rows than the cap is [`DbError::TooManyRows`].
pub fn dump_tables(db: &dyn ErpDb) -> Result<TableMap, SceneError> {
    let mut out = TableMap::new();
    for table in db.registry().tables() {
        let rows = db.run(&format!("{}__all", table.name), &[])?;
        if rows.rows.is_empty() {
            continue;
        }
        let mut list: Vec<Map<String, Value>> = Vec::with_capacity(rows.rows.len());
        for row in &rows.rows {
            let mut object = Map::new();
            for (column, value) in rows.columns.iter().zip(row) {
                object.insert(column.clone(), value.to_json());
            }
            list.push(object);
        }
        out.insert(table.name.clone(), list);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "scene_tables_test.rs"]
mod scene_tables_test;
