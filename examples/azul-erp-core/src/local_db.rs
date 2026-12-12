//! The local database: AzERP's tables in a file of this device, on turso (pure Rust SQLite).
//!
//! This is a shell. It has the final signatures and says "not built" where the engine work
//! belongs to lane L1. The remote database of design section 3.4 is a second implementation of
//! [`crate::db::ErpDb`] later; the screens do not change for it.
//!
//! lane L1: owns this file. It opens the database, runs the registered statements, writes the
//! transactions and the row images. The dependency `turso-azul` is already in the manifest.

use std::path::Path;

// The engine L1 runs on. The line stays until L1 calls it: cargo warns about a dependency no code
// names.
use turso as _;

use crate::db::{DbError, ErpDb, Rows, Touched, Tx, Val};
use crate::error::ErpError;
use crate::registry::Registry;

/// The database in a file of this device.
#[derive(Debug)]
pub struct LocalDb {
    registry: Registry,
}

impl LocalDb {
    /// Opens the database file at `path`, or makes it, and creates the tables of `reg`.
    ///
    /// # Errors
    ///
    /// [`DbError::NotBuilt`] until L1 writes it, then what the engine says.
    pub fn open(path: &Path, reg: Registry) -> Result<LocalDb, DbError> {
        let _ = (path, reg);
        Err(ErpError::not_built("LocalDb::open", "L1").into())
    }

    /// A database in memory, with the tables of `reg`. Nothing is written to a file.
    ///
    /// # Errors
    ///
    /// [`DbError::NotBuilt`] until L1 writes it, then what the engine says.
    pub fn in_memory(reg: Registry) -> Result<LocalDb, DbError> {
        let _ = reg;
        Err(ErpError::not_built("LocalDb::in_memory", "L1").into())
    }
}

impl ErpDb for LocalDb {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let _ = (statement, args);
        Err(ErpError::not_built("LocalDb::run", "L1").into())
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        let _ = f;
        Err(ErpError::not_built("LocalDb::transaction", "L1").into())
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        let _ = (table, pk);
        Err(ErpError::not_built("LocalDb::row_image", "L1").into())
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Err(ErpError::not_built("LocalDb::integrity_check", "L1").into())
    }
}

#[cfg(test)]
#[path = "local_db_test.rs"]
mod local_db_test;
