//! The registry: the tables, their columns and the named statements the database runs.
//!
//! The app never builds SQL from text a user typed. A statement is registered with a name, typed
//! parameters and a kind, and [`crate::db::ErpDb::run`] takes the name (design section 3.3).
//!
//! The types and the signatures below are the contract of design section 14.2. Lane L0 wrote them.
//! A signature changes only when main says so (`api_pin_test.rs` holds them).
//!
//! lane L1: owns this file. It writes the loader, the DDL generator, the generated per-table
//! statements and the filter fragments. The private fields of [`Registry`] are L1's to change.

use std::collections::BTreeMap;
use std::fmt;

use crate::error::ErpError;

/// The type of a column. `Money` is an INTEGER in minor units (cents).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColType {
    /// TEXT.
    Text,
    /// INTEGER.
    Integer,
    /// REAL.
    Real,
    /// INTEGER in minor units.
    Money,
}

/// How a table is merged between devices (design section 7.3, rule 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncClass {
    /// Master data and documents: the later clock wins per row.
    Rows,
    /// Journal lines, stock movements, audit logs, payments: immutable, merged as a union.
    Append,
    /// Computed from other rows: not shipped, rebuilt after a replay.
    Derived,
}

/// One column of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnDef {
    /// The column name.
    pub name: String,
    /// The column type.
    pub ty: ColType,
    /// `NOT NULL`.
    pub not_null: bool,
    /// `UNIQUE`.
    pub unique: bool,
    /// The SQL text of the default, if the column has one.
    pub default: Option<String>,
    /// The table and the column a foreign key points at.
    pub fk: Option<(String, String)>,
    /// A description for the schema browser.
    pub desc: Option<String>,
}

/// One table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableDef {
    /// The table name.
    pub name: String,
    /// The module of the ERP the table belongs to (`accounting`, `sales`, ...).
    pub module: String,
    /// The columns, in declaration order.
    pub columns: Vec<ColumnDef>,
    /// The primary key columns.
    pub pk: Vec<String>,
    /// The indices, each as its column list.
    pub indices: Vec<Vec<String>>,
    /// How the table is merged between devices.
    pub sync: SyncClass,
    /// Whether a change of a row writes an audit row.
    pub audited: bool,
}

/// What a statement does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StmtKind {
    /// Reads many rows.
    Read,
    /// Reads at most one row.
    ReadOne,
    /// Writes one row or a few.
    Write,
    /// Writes many rows of one table.
    Batch,
    /// Several statements in one transaction.
    Transaction,
    /// A fixed list, not SQL.
    Static,
}

/// One parameter of a statement.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamDef {
    /// The parameter name.
    pub name: String,
    /// The type of the value.
    pub ty: ColType,
    /// Whether the caller may leave it out (a missing optional parameter filters nothing).
    pub optional: bool,
    /// The value used when the caller leaves it out.
    pub default: Option<serde_json::Value>,
}

/// What a filter compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterOp {
    /// `column = ?`.
    Eq,
    /// `column LIKE ?`.
    Like,
    /// `column >= ?`.
    Ge,
    /// `column <= ?`.
    Le,
}

/// An optional filter of a list statement: the parameter that carries the value, the column it
/// compares, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    /// The parameter that carries the value.
    pub param: String,
    /// The column it compares.
    pub column: String,
    /// How it compares.
    pub op: FilterOp,
}

/// The rows a write touches: the table and the parameters that name the primary key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteTarget {
    /// The table.
    pub table: String,
    /// The parameters that carry the primary key.
    pub pk_params: Vec<String>,
}

/// One registered statement.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    /// The name the callers use.
    pub name: String,
    /// What it does.
    pub kind: StmtKind,
    /// The table it is about, if one.
    pub table: Option<String>,
    /// The SQL text, one entry per statement of a transaction.
    pub sql: Vec<String>,
    /// The parameters, in order.
    pub params: Vec<ParamDef>,
    /// The optional filters of a list.
    pub filters: Vec<Filter>,
    /// The columns a list may be sorted by.
    pub order_by: Vec<String>,
    /// The columns it returns.
    pub returns: Vec<String>,
    /// The rows a write touches.
    pub writes: Vec<WriteTarget>,
}

/// The packed JSON the registry is loaded from: the schema, the queries, the tools and the views,
/// as `(file name, JSON text)`.
///
/// lane L1: writes the constructor that packs the files of `../data/` (`include_str!`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataSet {
    /// The files, as `(name, JSON text)`.
    pub files: Vec<(String, String)>,
}

impl DataSet {
    /// A data set of these files.
    #[must_use]
    pub fn new(files: Vec<(String, String)>) -> DataSet {
        DataSet { files }
    }

    /// The text of the file called `name`.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&str> {
        self.files.iter().find(|(n, _)| n == name).map(|(_, text)| text.as_str())
    }
}

/// Why a registry was not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The loader is not built yet.
    NotBuilt(ErpError),
    /// A data file does not fit: its name and the reason, without any value of a row.
    Invalid {
        /// The file.
        file: String,
        /// What is wrong with it.
        why: String,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt(error) => write!(f, "{error}"),
            Self::Invalid { file, why } => write!(f, "the data file {file} does not fit: {why}"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<ErpError> for RegistryError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

/// The tables and the statements.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    tables: BTreeMap<String, TableDef>,
    statements: BTreeMap<String, Statement>,
}

impl Registry {
    /// The registry of the packed data: every table and every statement, checked.
    ///
    /// lane L1
    ///
    /// # Errors
    ///
    /// [`RegistryError::NotBuilt`] until L1 writes the loader, then the file and the reason.
    pub fn load(data: &DataSet) -> Result<Registry, RegistryError> {
        let _ = data;
        Err(ErpError::not_built("Registry::load", "L1").into())
    }

    /// A registry with no table and no statement.
    #[must_use]
    pub fn empty() -> Registry {
        Registry::default()
    }

    /// A registry of these tables and statements (a table or a statement of a name that is there
    /// already replaces it). For tests that need a small registry before the loader exists.
    #[must_use]
    pub fn from_parts(tables: Vec<TableDef>, statements: Vec<Statement>) -> Registry {
        Registry {
            tables: tables.into_iter().map(|t| (t.name.clone(), t)).collect(),
            statements: statements.into_iter().map(|s| (s.name.clone(), s)).collect(),
        }
    }

    /// The table called `name`.
    #[must_use]
    pub fn table(&self, name: &str) -> Option<&TableDef> {
        self.tables.get(name)
    }

    /// The statement called `name`.
    #[must_use]
    pub fn statement(&self, name: &str) -> Option<&Statement> {
        self.statements.get(name)
    }

    /// `CREATE TABLE` and `CREATE INDEX` for every table, money as INTEGER.
    ///
    /// lane L1: until it writes the generator, the list is empty.
    #[must_use]
    pub fn ddl(&self) -> Vec<String> {
        Vec::new()
    }

    /// Every table, by name.
    pub fn tables(&self) -> impl Iterator<Item = &TableDef> {
        self.tables.values()
    }
}

#[cfg(test)]
#[path = "registry_test.rs"]
mod registry_test;
