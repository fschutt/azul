//! The view model: what a list screen asks of the database and what it gets back.
//!
//! Design section 14.4 puts `GenericRecord`, `ListQuery` and `list` in `azul-erp/src/views/generic.rs`.
//! The two data types are here, because `azul-erp-core` has no libazul and the tests of the other
//! lanes need them without the app. The rest stays in the app, because it names the app's own
//! types (`View`, `ViewRecord`):
//!
//! ```ignore
//! // examples/azul-erp/src/views/generic.rs, lane L2
//! pub use azul_erp_core::view_model::{GenericRecord, ListQuery};
//! impl ViewRecord for GenericRecord { /* value(field) and set(field, text), dotted names, money formatting */ }
//! pub fn list(db: &dyn ErpDb, view: &View, q: &ListQuery) -> Result<Vec<GenericRecord>, DbError>;
//! ```
//!
//! lane L2: owns the app side. This file is L0's; a change of a field goes through main.

use crate::db::Val;

/// One row of one table, as the screens read it: the table and `(column, value)` in column order.
#[derive(Clone, Debug, PartialEq)]
pub struct GenericRecord {
    /// The table the row belongs to.
    pub table: String,
    /// The columns and their values.
    pub row: Vec<(String, Val)>,
}

impl GenericRecord {
    /// The value of `column`.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<&Val> {
        self.row.iter().find(|(name, _)| name == column).map(|(_, value)| value)
    }
}

/// What a list asks for: the filter box and the column filters, the sort, the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListQuery {
    /// `(parameter, text)` of the filters; a filter with no text filters nothing.
    pub filters: Vec<(String, String)>,
    /// The column to sort by and whether the order is descending.
    pub sort: Option<(String, bool)>,
    /// The most rows to return.
    pub limit: usize,
    /// How many rows to skip.
    pub offset: usize,
}

#[cfg(test)]
#[path = "view_model_test.rs"]
mod view_model_test;
