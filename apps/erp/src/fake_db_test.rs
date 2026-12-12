//! A database in memory for the tests of the app's own logic: the generated statements of the six
//! tables the sign-in uses (`<table>__get`, `__list`, `__count`, `__insert`, `__update`), as the
//! registry describes them (design section 14.2): a list leaves out the columns that hold a secret
//! (the password record, the second factor), a column that is none of the table's is refused, a column
//! that is NOT NULL without a default is required on insert, a unique column and a key are
//! checked. The real thing is `MemDb`; this one needs no turso.

use std::{collections::BTreeMap, sync::Mutex};

use azul_erp_core::{DbError, ErpDb, Registry, Rows, Touched, Tx, Val};

type Row = BTreeMap<String, Val>;
type Tables = BTreeMap<String, Vec<Row>>;

/// One table: its columns in order, the key, the unique columns, the required ones, the defaults.
struct Shape {
    table: &'static str,
    columns: &'static [&'static str],
    key: &'static [&'static str],
    unique: &'static [&'static str],
    required: &'static [&'static str],
    defaults: &'static [(&'static str, i64)],
}

static SHAPES: [Shape; 5] = [
    Shape {
        table: "users",
        columns: &[
            "id",
            "email",
            "full_name",
            "password_hash",
            "role_id",
            "is_active",
            "mfa_enabled",
            "failed_login_attempts",
            "locked_until",
            "last_login_at",
        ],
        key: &["id"],
        unique: &["email"],
        required: &["id", "email", "full_name", "password_hash", "role_id"],
        defaults: &[("is_active", 1), ("mfa_enabled", 0), ("failed_login_attempts", 0)],
    },
    Shape {
        table: "roles",
        columns: &["id", "name", "description", "is_system_role"],
        key: &["id"],
        unique: &["name"],
        required: &["id", "name"],
        defaults: &[("is_system_role", 0)],
    },
    Shape {
        table: "role_permissions",
        columns: &["role_id", "permission_key"],
        key: &["role_id", "permission_key"],
        unique: &[],
        required: &["role_id", "permission_key"],
        defaults: &[],
    },
    Shape {
        table: "audit_logs",
        columns: &["id", "user_id", "action", "table_name", "record_id", "old_values", "new_values"],
        key: &["id"],
        unique: &[],
        required: &["id", "action"],
        defaults: &[],
    },
    Shape {
        table: "tenant_settings",
        columns: &["key", "value", "data_type", "description"],
        key: &["key"],
        unique: &[],
        required: &["key", "value", "data_type"],
        defaults: &[],
    },
];

/// Whether a list leaves the column out (the registry's rule for the generated `__list`).
fn sensitive(name: &str) -> bool {
    ["hash", "secret", "token", "password", "credential", "mfa", "key_material"].iter().any(|s| name.contains(*s))
}

/// The in-memory database.
pub(crate) struct FakeDb {
    registry: Registry,
    tables: Mutex<Tables>,
}

impl FakeDb {
    pub(crate) fn new() -> FakeDb {
        FakeDb { registry: Registry::empty(), tables: Mutex::new(Tables::new()) }
    }

    /// Every row of `table`.
    pub(crate) fn rows(&self, table: &str) -> Vec<Row> {
        self.tables.lock().map(|t| t.get(table).cloned().unwrap_or_default()).unwrap_or_default()
    }

    /// Everything in the database as one text (what a test greps for a secret).
    pub(crate) fn dump(&self) -> String {
        format!("{:?}", self.tables.lock().map(|t| t.clone()).unwrap_or_default())
    }

    /// The value of `column` of the row of `table` whose `key` is `value`.
    pub(crate) fn cell(&self, table: &str, key: &str, value: &str, column: &str) -> Option<Val> {
        self.rows(table)
            .into_iter()
            .find(|row| row.get(key) == Some(&Val::from(value)))
            .and_then(|row| row.get(column).cloned())
    }

    fn apply(&self, tables: &mut Tables, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let Some((table, op)) = statement.split_once("__") else {
            return Err(DbError::UnknownStatement(statement.to_string()));
        };
        let Some(shape) = SHAPES.iter().find(|s| s.table == table) else {
            return Err(DbError::UnknownStatement(statement.to_string()));
        };
        let bad = |param: &str, why: &str| DbError::BadArgument {
            statement: statement.to_string(),
            param: param.to_string(),
            why: why.to_string(),
        };
        let columns: Vec<String> = shape.columns.iter().map(|c| (*c).to_string()).collect();
        let shown: Vec<String> = shape.columns.iter().filter(|c| !sensitive(c)).map(|c| (*c).to_string()).collect();
        let rows = tables.entry(table.to_string()).or_default();
        match op {
            "get" => {
                for (name, _) in args {
                    if !shape.key.contains(name) {
                        return Err(bad(name, "not a column of the key"));
                    }
                }
                let hit = rows.iter().find(|row| args.iter().all(|(name, value)| row.get(*name) == Some(value)));
                Ok(Rows {
                    columns: columns.clone(),
                    rows: hit.map(|row| columns.iter().map(|c| row.get(c).cloned().unwrap_or(Val::Null)).collect()).into_iter().collect(),
                })
            }
            "list" | "count" => {
                let mut limit = usize::MAX;
                for (name, value) in args {
                    match *name {
                        "limit" => {
                            if let Val::Int(n) = value {
                                limit = usize::try_from(*n).unwrap_or(usize::MAX);
                            }
                        }
                        "offset" | "q" | "sort_by" | "sort_order" => {}
                        column if shape.columns.contains(&column) && !sensitive(column) => {}
                        other => return Err(bad(other, "no such column")),
                    }
                }
                let hit = |row: &Row| {
                    args.iter().all(|(name, value)| {
                        shape.columns.contains(name) && row.get(*name).unwrap_or(&Val::Null) == value
                            || !shape.columns.contains(name)
                    })
                };
                let found: Vec<&Row> = rows.iter().filter(|r| hit(r)).collect();
                if op == "count" {
                    let count = i64::try_from(found.len()).unwrap_or(i64::MAX);
                    return Ok(Rows { columns: vec!["count".to_string()], rows: vec![vec![Val::Int(count)]] });
                }
                let body = found
                    .into_iter()
                    .take(limit)
                    .map(|row| shown.iter().map(|c| row.get(c).cloned().unwrap_or(Val::Null)).collect())
                    .collect();
                Ok(Rows { columns: shown, rows: body })
            }
            "insert" => {
                let mut row = Row::new();
                for (name, value) in args {
                    if !shape.columns.contains(name) {
                        return Err(bad(name, "no such column"));
                    }
                    row.insert((*name).to_string(), value.clone());
                }
                for (name, default) in shape.defaults {
                    row.entry((*name).to_string()).or_insert(Val::Int(*default));
                }
                for name in shape.required {
                    if matches!(row.get(*name), None | Some(Val::Null)) {
                        return Err(DbError::Constraint(format!("{table}.{name} is required")));
                    }
                }
                for name in shape.unique {
                    if rows.iter().any(|r| r.get(*name) == row.get(*name)) {
                        return Err(DbError::Constraint(format!("{table}.{name} is unique")));
                    }
                }
                if rows.iter().any(|r| shape.key.iter().all(|k| r.get(*k) == row.get(*k))) {
                    return Err(DbError::Constraint(format!("{table} has the key already")));
                }
                rows.push(row);
                Ok(Rows::default())
            }
            "update" => {
                for (name, _) in args {
                    if !shape.columns.contains(name) {
                        return Err(bad(name, "no such column"));
                    }
                }
                let key: Vec<(&str, &Val)> = args.iter().filter(|(n, _)| shape.key.contains(n)).map(|(n, v)| (*n, v)).collect();
                if key.len() != shape.key.len() {
                    return Err(bad("key", "the key columns are required"));
                }
                let Some(row) = rows.iter_mut().find(|r| key.iter().all(|(n, v)| r.get(*n) == Some(*v))) else {
                    return Ok(Rows::default());
                };
                for (name, value) in args {
                    if !shape.key.contains(name) {
                        row.insert((*name).to_string(), value.clone());
                    }
                }
                Ok(Rows::default())
            }
            _ => Err(DbError::UnknownStatement(statement.to_string())),
        }
    }
}

struct FakeTx<'a> {
    db: &'a FakeDb,
    tables: &'a mut Tables,
}

impl Tx for FakeTx<'_> {
    fn run(&mut self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        self.db.apply(self.tables, statement, args)
    }
}

impl ErpDb for FakeDb {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let mut guard = self.tables.lock().map_err(|_| DbError::Busy)?;
        self.apply(&mut guard, statement, args)
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        let mut guard = self.tables.lock().map_err(|_| DbError::Busy)?;
        let mut work = guard.clone();
        let result = f(&mut FakeTx { db: self, tables: &mut work });
        match result {
            Ok(()) => {
                *guard = work;
                Ok(Touched::default())
            }
            Err(e) => Err(e),
        }
    }

    fn row_image(&self, _table: &str, _pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        Ok(None)
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Ok(())
    }
}
