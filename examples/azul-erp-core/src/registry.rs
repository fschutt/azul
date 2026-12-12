//! The registry: the tables, their columns and the named statements the database runs.
//!
//! The app never builds SQL from text a user typed. A statement is registered with a name, typed
//! parameters and a kind, and [`crate::db::ErpDb::run`] takes the name (design section 3.3).
//!
//! The types and the signatures below are the contract of design section 14.2. Lane L0 wrote them.
//! A signature changes only when main says so (`api_pin_test.rs` holds them).
//!
//! lane L1: owns this file. The loader reads `data/schema.json` (the tables, normalised as
//! `data/SCRUB.md` says), `data/queries/*.json` (the named statements), `data/money_columns.json`,
//! `data/sync_classes.json` and `data/immutable.json`. The submodules do the work:
//!
//! - `schema`: the tables, the foreign key check, the DDL and the triggers;
//! - `queries`: the statements of the query files, their filters and the rows a write touches;
//! - `generated`: `<table>__get`, `__exists`, `__list`, `__count`, `__all`, `__insert`, `__update`,
//!   `__delete` and `__soft_delete` for every table;
//! - `sqltext`: reading SQL text (placeholders, literals, the top level of a statement).
//!
//! Every placeholder of the SQL is a named `:param`. The private fields of [`Registry`] are L1's
//! to change.

use std::collections::BTreeMap;
use std::fmt;

use crate::error::ErpError;

mod generated;
mod queries;
mod schema;
pub(crate) mod sqltext;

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

static SCHEMA_FILES: [(&str, &str); 4] = [
    ("schema.json", include_str!("../data/schema.json")),
    ("money_columns.json", include_str!("../data/money_columns.json")),
    ("sync_classes.json", include_str!("../data/sync_classes.json")),
    ("immutable.json", include_str!("../data/immutable.json")),
];

static QUERY_FILES: [(&str, &str); 27] = [
    ("queries/accounting.json", include_str!("../data/queries/accounting.json")),
    ("queries/admin.json", include_str!("../data/queries/admin.json")),
    ("queries/ap.json", include_str!("../data/queries/ap.json")),
    ("queries/ar.json", include_str!("../data/queries/ar.json")),
    ("queries/assets.json", include_str!("../data/queries/assets.json")),
    ("queries/auth.json", include_str!("../data/queries/auth.json")),
    ("queries/banking.json", include_str!("../data/queries/banking.json")),
    ("queries/billing.json", include_str!("../data/queries/billing.json")),
    ("queries/common.json", include_str!("../data/queries/common.json")),
    ("queries/comms.json", include_str!("../data/queries/comms.json")),
    ("queries/core.json", include_str!("../data/queries/core.json")),
    ("queries/crm.json", include_str!("../data/queries/crm.json")),
    ("queries/dashboard.json", include_str!("../data/queries/dashboard.json")),
    ("queries/data.json", include_str!("../data/queries/data.json")),
    ("queries/ecommerce.json", include_str!("../data/queries/ecommerce.json")),
    ("queries/hr.json", include_str!("../data/queries/hr.json")),
    ("queries/imports.json", include_str!("../data/queries/imports.json")),
    ("queries/inventory.json", include_str!("../data/queries/inventory.json")),
    ("queries/logistics.json", include_str!("../data/queries/logistics.json")),
    ("queries/manufacturing.json", include_str!("../data/queries/manufacturing.json")),
    ("queries/pm.json", include_str!("../data/queries/pm.json")),
    ("queries/procurement.json", include_str!("../data/queries/procurement.json")),
    ("queries/quality.json", include_str!("../data/queries/quality.json")),
    ("queries/returns.json", include_str!("../data/queries/returns.json")),
    ("queries/sales.json", include_str!("../data/queries/sales.json")),
    ("queries/support.json", include_str!("../data/queries/support.json")),
    ("queries/system.json", include_str!("../data/queries/system.json")),
];

impl DataSet {
    /// The data that ships with the crate: the schema and its companions, the 27 query files and
    /// the files of `data/ui/` (see [`crate::data_ui`]), packed with `include_str!`.
    #[must_use]
    pub fn embedded() -> DataSet {
        let mut files: Vec<(String, String)> = Vec::new();
        for (name, text) in SCHEMA_FILES.iter().chain(QUERY_FILES.iter()) {
            files.push(((*name).to_string(), (*text).to_string()));
        }
        for (name, text) in crate::data_ui::files() {
            files.push(((*name).to_string(), (*text).to_string()));
        }
        DataSet { files }
    }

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

/// One object of the DDL: a table, an index or a trigger, with the SQL that creates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DdlObject {
    /// `"table"`, `"index"` or `"trigger"`.
    pub kind: &'static str,
    /// The name of the object in the database.
    pub name: String,
    /// The table it belongs to.
    pub table: String,
    /// The SQL that creates it.
    pub sql: String,
}

/// A column that locks a row: `data/immutable.json` makes a row of `table` unchangeable once its
/// `column` holds one of the `locked` values. The loader of a scene holds the column back while it
/// writes the rows that depend on the row (design section 8.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedColumn {
    /// The table.
    pub table: String,
    /// The column that locks the row (`status`).
    pub column: String,
    /// The values that lock it (`POSTED`, `REVERSED`).
    pub locked: Vec<String>,
}

/// The tables and the statements.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    tables: BTreeMap<String, TableDef>,
    statements: BTreeMap<String, Statement>,
    triggers: Vec<DdlObject>,
    locked: Vec<LockedColumn>,
    create_order: Vec<String>,
    tenant_tables: Vec<String>,
    templates: Vec<String>,
}

pub(crate) fn invalid(file: &str, why: impl Into<String>) -> RegistryError {
    RegistryError::Invalid { file: file.to_string(), why: why.into() }
}

fn parse_file(data: &DataSet, name: &str) -> Result<serde_json::Value, RegistryError> {
    let text = data.file(name).ok_or_else(|| invalid(name, "the file is not in the data set"))?;
    serde_json::from_str(text).map_err(|e| invalid(name, format!("it is not JSON: {e}")))
}

impl Registry {
    /// The registry of the packed data: every table and every statement, checked.
    ///
    /// The files are `schema.json`, `money_columns.json`, `sync_classes.json`, `immutable.json`
    /// (optional) and every `queries/*.json`. A file that does not fit fails the load with its name
    /// and the reason.
    ///
    /// lane L1
    ///
    /// # Errors
    ///
    /// [`RegistryError::Invalid`] with the file and the reason: a missing file, JSON that does not
    /// parse, a column of a type the registry does not know, a foreign key that points nowhere, a
    /// statement that uses a parameter it does not declare, two statements of one name.
    pub fn load(data: &DataSet) -> Result<Registry, RegistryError> {
        let schema = schema::load(data)?;
        let loaded = queries::load(data, &schema.tables)?;
        let mut statements: BTreeMap<String, Statement> = BTreeMap::new();
        for table in schema.tables.values() {
            for statement in generated::all(table) {
                statements.insert(statement.name.clone(), statement);
            }
        }
        for statement in loaded.statements {
            if statements.contains_key(&statement.name) {
                return Err(invalid("queries", format!("the statement {} is registered twice", statement.name)));
            }
            statements.insert(statement.name.clone(), statement);
        }
        let create_order = schema::create_order(&schema.tables);
        Ok(Registry {
            tables: schema.tables,
            statements,
            triggers: schema.triggers,
            locked: schema.locked,
            create_order,
            tenant_tables: schema.tenant_tables,
            templates: loaded.templates.into_keys().collect(),
        })
    }

    /// The registry of the data that ships with the crate ([`DataSet::embedded`]).
    ///
    /// # Errors
    ///
    /// As [`Registry::load`]. The shipped data is tested to load.
    pub fn embedded() -> Result<Registry, RegistryError> {
        Registry::load(&DataSet::embedded())
    }

    /// A registry with no table and no statement.
    #[must_use]
    pub fn empty() -> Registry {
        Registry::default()
    }

    /// A registry of these tables and statements (a table or a statement of a name that is there
    /// already replaces it). For tests that need a small registry. Every table gets its generated
    /// statements (`<table>__get`, `__list`, `__insert`, ...), and a statement of the same name that
    /// is given replaces the generated one.
    #[must_use]
    pub fn from_parts(tables: Vec<TableDef>, statements: Vec<Statement>) -> Registry {
        let tables: BTreeMap<String, TableDef> = tables.into_iter().map(|t| (t.name.clone(), t)).collect();
        let mut all: BTreeMap<String, Statement> = BTreeMap::new();
        for table in tables.values() {
            for statement in generated::all(table) {
                all.insert(statement.name.clone(), statement);
            }
        }
        for statement in statements {
            all.insert(statement.name.clone(), statement);
        }
        let create_order = schema::create_order(&tables);
        Registry { tables, statements: all, triggers: Vec::new(), locked: Vec::new(), create_order, tenant_tables: Vec::new(), templates: Vec::new() }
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

    /// `CREATE TABLE` and `CREATE INDEX` for every table, money as INTEGER, then the triggers of
    /// `data/immutable.json`.
    #[must_use]
    pub fn ddl(&self) -> Vec<String> {
        self.ddl_objects().into_iter().map(|object| object.sql).collect()
    }

    /// The objects of [`Registry::ddl`], each with its kind and its name: the tables in an order
    /// where a table follows the tables its foreign keys point at, then the indices, then the
    /// triggers.
    #[must_use]
    pub fn ddl_objects(&self) -> Vec<DdlObject> {
        let mut out = Vec::new();
        for name in &self.create_order {
            if let Some(table) = self.tables.get(name) {
                out.push(DdlObject { kind: "table", name: name.clone(), table: name.clone(), sql: schema::create_table(table) });
            }
        }
        for name in &self.create_order {
            if let Some(table) = self.tables.get(name) {
                for columns in &table.indices {
                    out.push(DdlObject {
                        kind: "index",
                        name: schema::index_name(name, columns),
                        table: name.clone(),
                        sql: schema::create_index(name, columns),
                    });
                }
            }
        }
        out.extend(self.triggers.iter().cloned());
        out
    }

    /// Every table, by name.
    pub fn tables(&self) -> impl Iterator<Item = &TableDef> {
        self.tables.values()
    }

    /// Every statement, by name.
    pub fn statements(&self) -> impl Iterator<Item = &Statement> {
        self.statements.values()
    }

    /// The columns that lock a row of a table once they hold a locked value.
    #[must_use]
    pub fn locked_columns(&self) -> &[LockedColumn] {
        &self.locked
    }

    /// The names of the tables in the order they are created: a table after the tables its foreign
    /// keys point at.
    #[must_use]
    pub fn create_order(&self) -> &[String] {
        &self.create_order
    }

    /// The tables that had a `tenant_id` column in the old schema. The loader dropped the column
    /// and its foreign key to `tenant_settings` (one company per database).
    #[must_use]
    pub fn dropped_tenant_tables(&self) -> &[String] {
        &self.tenant_tables
    }

    /// The old names of the template queries (`generic_get_by_id`, ...). [`Registry::generic`]
    /// finds the generated statement that replaces one.
    #[must_use]
    pub fn templates(&self) -> &[String] {
        &self.templates
    }

    /// The generated statement that replaces the template `template` for `table`: for
    /// `generic_get_by_id` and `person`, the statement `person__get`.
    #[must_use]
    pub fn generic(&self, template: &str, table: &str) -> Option<&Statement> {
        let suffix = queries::template_suffix(template)?;
        self.statements.get(&format!("{table}__{suffix}"))
    }

    /// Every foreign key as `(table, column, target table, target column)`.
    #[must_use]
    pub fn foreign_keys(&self) -> Vec<(String, String, String, String)> {
        let mut out = Vec::new();
        for table in self.tables.values() {
            for column in &table.columns {
                if let Some((target, target_column)) = &column.fk {
                    out.push((table.name.clone(), column.name.clone(), target.clone(), target_column.clone()));
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "registry_test.rs"]
mod registry_test;
