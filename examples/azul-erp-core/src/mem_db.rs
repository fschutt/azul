//! The in-memory database of the tests and of `from_scene`: no file, no keyring, no network.
//!
//! It is [`crate::local_db::LocalDb`] on a database that lives in memory, so a test runs the same
//! engine, the same SQL, the same triggers and the same caps as the app. Two `MemDb`s never see
//! each other's rows. The database is gone when the `MemDb` is dropped.
//!
//! lane L1: owns this file.

use std::collections::BTreeSet;

use crate::db::{DbError, ErpDb, Limits, Rows, Touched, Tx, Val};
use crate::local_db::{ColumnInfo, LocalDb, PrepareReport};
use crate::registry::Registry;

/// A database that lives in memory and is gone when it is dropped.
#[derive(Debug)]
pub struct MemDb {
    inner: LocalDb,
}

impl MemDb {
    /// An empty database with the tables of `registry`.
    ///
    /// # Errors
    ///
    /// What the engine says when a table cannot be made.
    pub fn new(registry: Registry) -> Result<MemDb, DbError> {
        Ok(MemDb { inner: LocalDb::in_memory(registry)? })
    }

    /// The limits of this database.
    #[must_use]
    pub fn limits(&self) -> Limits {
        self.inner.limits()
    }

    /// Sets the limits (see [`LocalDb::set_limits`]): the sentences say which value was capped.
    pub fn set_limits(&mut self, asked: Limits) -> Vec<String> {
        self.inner.set_limits(asked)
    }

    /// Prepares the SQL of every statement without running it (see [`LocalDb::prepare_all`]).
    #[must_use]
    pub fn prepare_all(&self) -> PrepareReport {
        self.inner.prepare_all()
    }

    /// The columns of `table` as the engine reports them (see [`LocalDb::table_info`]).
    ///
    /// # Errors
    ///
    /// As [`LocalDb::table_info`].
    pub fn table_info(&self, table: &str) -> Result<Vec<ColumnInfo>, DbError> {
        self.inner.table_info(table)
    }

    /// The names of the tables, indices and triggers (see [`LocalDb::object_names`]).
    ///
    /// # Errors
    ///
    /// As [`LocalDb::object_names`].
    pub fn object_names(&self) -> Result<BTreeSet<String>, DbError> {
        self.inner.object_names()
    }
}

impl ErpDb for MemDb {
    fn registry(&self) -> &Registry {
        self.inner.registry()
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        self.inner.run(statement, args)
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        self.inner.transaction(f)
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        self.inner.row_image(table, pk)
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        self.inner.integrity_check()
    }
}

#[cfg(test)]
#[path = "mem_db_test.rs"]
mod mem_db_test;
