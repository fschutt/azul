//! Why a change was not published, replayed or migrated.
//!
//! lane L4: owns this file. It adds the variants the replay needs (a gap, a conflict, a device that
//! is behind). It keeps the names that are here.

use std::fmt;

use azul_erp_core::db::DbError;
use azul_erp_core::error::ErpError;

/// Why a change file was not written, read or applied.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncError {
    /// The function is not built yet.
    NotBuilt(ErpError),
    /// A text is not a change file: what is wrong with it.
    Format(String),
    /// A change file is larger than the cap.
    TooLarge {
        /// The size of the text, in bytes.
        bytes: usize,
        /// The cap, in bytes.
        cap: usize,
    },
    /// The folder failed: what it said.
    Folder(String),
    /// The database failed.
    Db(DbError),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt(error) => write!(f, "{error}"),
            Self::Format(why) => write!(f, "the change file does not fit: {why}"),
            Self::TooLarge { bytes, cap } => {
                write!(f, "the change file is {bytes} bytes, over the cap of {cap} bytes")
            }
            Self::Folder(why) => write!(f, "the sync folder failed: {why}"),
            Self::Db(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<ErpError> for SyncError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

impl From<DbError> for SyncError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

#[cfg(test)]
#[path = "error_test.rs"]
mod error_test;
