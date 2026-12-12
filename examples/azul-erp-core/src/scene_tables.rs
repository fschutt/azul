//! The tables of a scene, loaded into a database and dumped out of one.
//!
//! Fixtures and scenes both carry tables in the form [`TableMap`]: for each table, its rows as
//! JSON objects. [`load_tables`] checks them against the registry (an unknown table or column
//! fails with its name, a value of the wrong type fails with the table, the row and the column) and
//! writes them in one transaction. [`dump_tables`] reads every table back, so a scene is the
//! database row for row.
//!
//! This is a shell: the signatures are the contract of design section 14.5, the bodies are lane
//! L1's.
//!
//! lane L1: owns this file. Lane L5 uses both functions for the fixtures and never edits it.

use std::fmt;

use crate::db::{DbError, ErpDb};
use crate::error::ErpError;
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

/// Writes `tables` into `db`, in one transaction: all of them or none.
///
/// lane L1
///
/// # Errors
///
/// [`SceneError::NotBuilt`] until L1 writes it, then the unknown table, the unknown column, the
/// value of the wrong type, or what the database says.
pub fn load_tables(db: &dyn ErpDb, tables: &TableMap) -> Result<(), SceneError> {
    let _ = (db, tables);
    Err(ErpError::not_built("load_tables", "L1").into())
}

/// Reads every table of `db` back into the form of a scene.
///
/// The design (section 14.5) writes the return type as `BTreeMap<..>`. A read can fail, so it is a
/// `Result` here.
///
/// lane L1
///
/// # Errors
///
/// [`SceneError::NotBuilt`] until L1 writes it, then what the database says.
pub fn dump_tables(db: &dyn ErpDb) -> Result<TableMap, SceneError> {
    let _ = db;
    Err(ErpError::not_built("dump_tables", "L1").into())
}

#[cfg(test)]
#[path = "scene_tables_test.rs"]
mod scene_tables_test;
