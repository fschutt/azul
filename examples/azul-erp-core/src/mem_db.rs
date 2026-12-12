//! The in-memory database of the tests and of `from_scene`: no file, no keyring, no network.
//!
//! This is a shell. It can be made, and every call that needs data says "not built" until lane L1
//! fills it (design section 14.1: MemDb lands on day 3 of the plan). Other lanes write against the
//! trait and the constructor now.
//!
//! lane L1: owns this file.

use crate::db::{DbError, ErpDb, Rows, Touched, Tx, Val};
use crate::error::ErpError;
use crate::registry::Registry;

/// A database that lives in memory and is gone when it is dropped.
#[derive(Debug)]
pub struct MemDb {
    registry: Registry,
}

impl MemDb {
    /// An empty database with the tables of `registry`.
    ///
    /// The shell opens nothing: it holds the registry, and every call that needs data returns
    /// [`DbError::NotBuilt`].
    ///
    /// # Errors
    ///
    /// What the engine says when the tables cannot be created, once L1 writes it.
    pub fn new(registry: Registry) -> Result<MemDb, DbError> {
        Ok(MemDb { registry })
    }
}

impl ErpDb for MemDb {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let _ = (statement, args);
        Err(ErpError::not_built("MemDb::run", "L1").into())
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        let _ = f;
        Err(ErpError::not_built("MemDb::transaction", "L1").into())
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        let _ = (table, pk);
        Err(ErpError::not_built("MemDb::row_image", "L1").into())
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Err(ErpError::not_built("MemDb::integrity_check", "L1").into())
    }
}

#[cfg(test)]
#[path = "mem_db_test.rs"]
mod mem_db_test;
