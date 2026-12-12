//! The move of the asset files of the old ERP into the database (design sections 7 and 14.6).
//!
//! Lane L0 wrote the types and the shell. The shell returns [`MigrateError::NotBuilt`] until L4 fills
//! it.
//!
//! lane L4: owns this file. It keeps the signature and the names below.

use std::fmt;

use azul_erp_core::db::{DbError, ErpDb};
use azul_erp_core::error::ErpError;

/// What a migration did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// How many files were moved into the database.
    pub migrated: usize,
    /// The files that were left out: the name and the reason.
    pub skipped: Vec<(String, String)>,
}

/// Why a migration stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum MigrateError {
    /// The function is not built yet.
    NotBuilt(ErpError),
    /// The database failed.
    Db(DbError),
    /// A file is not what a migration reads: its name and why.
    Format {
        /// The name of the file.
        file: String,
        /// What is wrong with it.
        why: String,
    },
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt(error) => write!(f, "{error}"),
            Self::Db(error) => write!(f, "{error}"),
            Self::Format { file, why } => write!(f, "the file {file} cannot be migrated: {why}"),
        }
    }
}

impl std::error::Error for MigrateError {}

impl From<ErpError> for MigrateError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

impl From<DbError> for MigrateError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

/// Moves the asset files `files` (name and bytes) into the database.
///
/// lane L4
///
/// # Errors
///
/// A [`MigrateError`]: the database failed, or a file is not what the migration reads.
pub fn migrate_assets(db: &dyn ErpDb, files: &[(String, Vec<u8>)]) -> Result<MigrationReport, MigrateError> {
    let _ = (db, files);
    Err(ErpError::not_built("migrate_assets", "L4").into())
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod migrate_test;
