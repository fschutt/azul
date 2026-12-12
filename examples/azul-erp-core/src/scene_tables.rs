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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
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

/// One checked row: its table, its number in the table of the scene, and the column values by name.
struct Row<'a> {
    table: &'a TableDef,
    index: usize,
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
            out.push(Row { table, index, args });
        }
    }
    Ok(out)
}

/// A value of a column that a foreign key points at: the table, the column and the value.
type Key = (String, String, String);

fn key_of(value: &Val) -> String {
    format!("{value:?}")
}

/// The keys `row` provides: its values in the columns that some foreign key points at.
fn provided(row: &Row<'_>, targets: &BTreeSet<(String, String)>) -> Vec<Key> {
    let mut out = Vec::new();
    for (table, column) in targets {
        if *table == row.table.name {
            if let Some(value) = row.args.get(column) {
                out.push((table.clone(), column.clone(), key_of(value)));
            }
        }
    }
    out
}

/// The foreign key columns of `row` whose target row is in the scene and is not the row itself:
/// the column and the key it needs.
fn needs(row: &Row<'_>, in_scene: &BTreeSet<Key>, own: &[Key]) -> Vec<(String, Key)> {
    let mut out = Vec::new();
    for column in &row.table.columns {
        let Some((target, target_column)) = &column.fk else { continue };
        let Some(value) = row.args.get(&column.name).filter(|v| **v != Val::Null) else { continue };
        let key = (target.clone(), target_column.clone(), key_of(value));
        if in_scene.contains(&key) && !own.contains(&key) {
            out.push((column.name.clone(), key));
        }
    }
    out
}

/// The statements that write the rows, in an order that satisfies the foreign keys.
///
/// A row is written when every row it points at is written (a row that points at itself is no
/// obstacle). The tables are in the order of their foreign keys, but a cycle (employees and users,
/// invoices and credit notes) makes that order only a guess, so the rows decide: each written row
/// frees the rows that wait for it. When no row can go on, the cycle is broken at the first row whose
/// waiting columns may be empty: it is written with them left out and patched with `<table>__update`
/// at the end. When there is no such row, the scene cannot be written in any order and the error says
/// where.
///
/// A row that a locked column locks (a posted journal entry: `data/immutable.json`) is written with
/// that column left out, so that it takes its open default, and the column is patched in the last
/// step, after the rows that depend on it (its journal lines) are in.
fn plan(registry: &Registry, mut rows: Vec<Row<'_>>) -> Result<Vec<Op>, SceneError> {
    let mut targets: BTreeSet<(String, String)> = BTreeSet::new();
    for (_, _, target, target_column) in registry.foreign_keys() {
        targets.insert((target, target_column));
    }
    let position: BTreeMap<&str, usize> = registry.create_order().iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    rows.sort_by_key(|row| position.get(row.table.name.as_str()).copied().unwrap_or(usize::MAX));

    let provides: Vec<Vec<Key>> = rows.iter().map(|row| provided(row, &targets)).collect();
    let in_scene: BTreeSet<Key> = provides.iter().flatten().cloned().collect();
    let mut open: Vec<usize> = Vec::with_capacity(rows.len());
    let mut waiting: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let keys: BTreeSet<Key> = needs(row, &in_scene, &provides[i]).into_iter().map(|(_, key)| key).collect();
        open.push(keys.len());
        for key in keys {
            waiting.entry(key).or_default().push(i);
        }
    }

    let mut done: BTreeSet<Key> = BTreeSet::new();
    let mut written = vec![false; rows.len()];
    let mut queue: VecDeque<usize> = (0..rows.len()).filter(|i| open[*i] == 0).collect();
    let held: Vec<Option<String>> = rows.iter().map(|row| held_column(registry, row)).collect();
    let mut inserts = Vec::new();
    let mut patches = Vec::new();
    let mut count = 0;
    while count < rows.len() {
        while let Some(i) = queue.pop_front() {
            if written[i] {
                continue;
            }
            written[i] = true;
            count += 1;
            inserts.push(insert_op(&rows[i], held[i].as_ref().map_or(&[][..], std::slice::from_ref)));
            release(&provides[i], &mut done, &mut waiting, &mut open, &mut queue);
        }
        if count == rows.len() {
            break;
        }
        // A cycle: no row can go on.
        let mut broken = None;
        let mut stuck = None;
        for (i, row) in rows.iter().enumerate().filter(|(i, _)| !written[*i]) {
            let blocked: Vec<String> =
                needs(row, &in_scene, &provides[i]).into_iter().filter(|(_, key)| !done.contains(key)).map(|(column, _)| column).collect();
            let all_empty_ok = blocked.iter().all(|name| row.table.columns.iter().any(|c| c.name == *name && !c.not_null && c.default.is_none()));
            if all_empty_ok {
                broken = Some((i, blocked));
                break;
            }
            if stuck.is_none() {
                stuck = blocked.into_iter().find(|name| row.table.columns.iter().any(|c| c.name == *name && (c.not_null || c.default.is_some()))).map(|name| (i, name));
            }
        }
        match broken {
            Some((i, blocked)) => {
                written[i] = true;
                count += 1;
                let mut left_out = blocked.clone();
                left_out.extend(held[i].iter().cloned());
                inserts.push(insert_op(&rows[i], &left_out));
                patches.push(patch_op(&rows[i], &blocked));
                release(&provides[i], &mut done, &mut waiting, &mut open, &mut queue);
            }
            None => {
                let (i, column) = stuck.unwrap_or((0, String::new()));
                let (table, index) = rows.get(i).map_or((String::new(), 0), |row| (row.table.name.clone(), row.index));
                return Err(wrong(&table, index, &column, "the rows point at each other and this column cannot be left empty: no order writes them"));
            }
        }
    }
    inserts.extend(patches);
    for (i, row) in rows.iter().enumerate() {
        if let Some(column) = held[i].as_deref() {
            inserts.push(patch_op(row, &[column.to_string()]));
        }
    }
    Ok(inserts)
}

/// The locking column of `row` when the row holds a locked value and the column has an open default
/// to take in the meantime.
fn held_column(registry: &Registry, row: &Row<'_>) -> Option<String> {
    let lock = registry.locked_columns().iter().find(|l| l.table == row.table.name)?;
    let Some(Val::Text(value)) = row.args.get(&lock.column) else { return None };
    let has_default = row.table.columns.iter().any(|c| c.name == lock.column && c.default.is_some());
    (has_default && lock.locked.contains(value)).then(|| lock.column.clone())
}

/// Records the keys a written row provides and frees the rows that waited for them.
fn release(keys: &[Key], done: &mut BTreeSet<Key>, waiting: &mut BTreeMap<Key, Vec<usize>>, open: &mut [usize], queue: &mut VecDeque<usize>) {
    for key in keys {
        if !done.insert(key.clone()) {
            continue;
        }
        for j in waiting.remove(key).unwrap_or_default() {
            if let Some(count) = open.get_mut(j) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    queue.push_back(j);
                }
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
    let ops = plan(registry, rows)?;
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
