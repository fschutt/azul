//! The error of a function that is not built yet.
//!
//! Every shell of lane L0 that a later lane fills returns [`ErpError::NotBuilt`]. A shell never
//! panics and never returns a made-up answer.

use std::fmt;

/// An error that belongs to no database, registry or scene failure of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErpError {
    /// The function has its final signature, and its body is not written yet.
    NotBuilt {
        /// The function that is not built.
        what: &'static str,
        /// The lane that writes it (`"L1"`, `"L3a"`, ...).
        lane: &'static str,
    },
}

impl ErpError {
    /// The error of the function `what`, which lane `lane` writes.
    #[must_use]
    pub const fn not_built(what: &'static str, lane: &'static str) -> Self {
        Self::NotBuilt { what, lane }
    }
}

impl fmt::Display for ErpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt { what, lane } => write!(f, "{what} is not built yet (lane {lane})"),
        }
    }
}

impl std::error::Error for ErpError {}

#[cfg(test)]
#[path = "error_test.rs"]
mod error_test;
