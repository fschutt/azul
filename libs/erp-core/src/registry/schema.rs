//! The tables: `schema.json` and its three companions become [`TableDef`]s and DDL.
//!
//! The loader normalises the schema of the old ERP (design section 4.3). It is documented in
//! `data/SCRUB.md` and tested in `tests/registry_schema.rs`:
//!
//! - every column called `tenant_id` goes, with the foreign keys to `tenant_settings(tenant_id)`
//!   and the index entries that name it (one company per database);
//! - a money column (`data/money_columns.json`) is an INTEGER in minor units, every other
//!   NUMERIC or DECIMAL column is a REAL;
//! - the columns of a table are sorted by name, and the primary key follows that order;
//! - a foreign key must point at a column that exists and that is the primary key or unique, or
//!   the load fails.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{invalid, parse_file, DdlObject, LockedColumn};
use crate::registry::{ColType, ColumnDef, DataSet, RegistryError, SyncClass, TableDef};

/// What the schema files give.
pub(super) struct Loaded {
    pub tables: BTreeMap<String, TableDef>,
    /// The tables that had a `tenant_id` column.
    pub tenant_tables: Vec<String>,
    /// The triggers of `immutable.json`.
    pub triggers: Vec<DdlObject>,
    /// The columns that lock a row.
    pub locked: Vec<LockedColumn>,
}

fn string_list(file: &str, doc: &Value, key: &str) -> Result<Vec<String>, RegistryError> {
    let Some(list) = doc.get(key) else { return Ok(Vec::new()) };
    let Some(items) = list.as_array() else { return Err(invalid(file, format!("{key} is not a list"))) };
    items
        .iter()
        .map(|item| {
            item.as_str().map(str::to_string).ok_or_else(|| invalid(file, format!("an entry of {key} is not a text")))
        })
        .collect()
}

/// Loads `schema.json`, `money_columns.json`, `sync_classes.json` and `immutable.json`.
pub(super) fn load(data: &DataSet) -> Result<Loaded, RegistryError> {
    let schema = parse_file(data, "schema.json")?;
    let money_doc = parse_file(data, "money_columns.json")?;
    let money: BTreeSet<String> = string_list("money_columns.json", &money_doc, "columns")?.into_iter().collect();
    let sync_doc = parse_file(data, "sync_classes.json")?;
    let append: BTreeSet<String> = string_list("sync_classes.json", &sync_doc, "append")?.into_iter().collect();
    let derived: BTreeSet<String> = string_list("sync_classes.json", &sync_doc, "derived")?.into_iter().collect();

    let modules = schema
        .get("modules")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("schema.json", "there is no object called modules"))?;
    let mut tables: BTreeMap<String, TableDef> = BTreeMap::new();
    let mut tenant_tables = Vec::new();
    let mut money_used: BTreeSet<String> = BTreeSet::new();
    for (module, body) in modules {
        // A module without tables (the old file has one that only lists columns) is not a module of tables.
        let Some(module_tables) = body.get("tables").and_then(Value::as_object) else { continue };
        for (name, table) in module_tables {
            let ctx = Ctx { money: &money, append: &append, derived: &derived };
            let (def, had_tenant) = table_of(module, name, table, &ctx, &mut money_used)?;
            if had_tenant {
                tenant_tables.push(name.clone());
            }
            if tables.insert(name.clone(), def).is_some() {
                return Err(invalid("schema.json", format!("the table {name} is declared twice")));
            }
        }
    }
    if tables.is_empty() {
        return Err(invalid("schema.json", "the schema has no table"));
    }
    if let Some(unused) = money.iter().find(|entry| !money_used.contains(*entry)) {
        return Err(invalid("money_columns.json", format!("{unused} is not a NUMERIC column of the schema")));
    }
    for name in append.iter().chain(derived.iter()) {
        if !tables.contains_key(name) {
            return Err(invalid("sync_classes.json", format!("the table {name} does not exist")));
        }
    }
    check_foreign_keys(&tables)?;
    let (triggers, locked) = match data.file("immutable.json") {
        Some(_) => {
            let doc = parse_file(data, "immutable.json")?;
            (triggers_of(&doc, &tables)?, locked_columns_of(&doc)?)
        }
        None => (Vec::new(), Vec::new()),
    };
    Ok(Loaded { tables, tenant_tables, triggers, locked })
}

struct Ctx<'a> {
    money: &'a BTreeSet<String>,
    append: &'a BTreeSet<String>,
    derived: &'a BTreeSet<String>,
}

fn table_of(
    module: &str,
    name: &str,
    table: &Value,
    ctx: &Ctx<'_>,
    money_used: &mut BTreeSet<String>,
) -> Result<(TableDef, bool), RegistryError> {
    let columns = table
        .get("columns")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("schema.json", format!("the table {name} has no columns")))?;
    let mut names: Vec<&String> = columns.keys().collect();
    names.sort();
    let had_tenant = columns.contains_key("tenant_id");
    let mut defs = Vec::new();
    let mut pk = Vec::new();
    for column in names {
        if column == "tenant_id" {
            continue;
        }
        let spec = columns.get(column).unwrap_or(&Value::Null);
        let def = column_of(name, column, spec, ctx, money_used)?;
        if spec.get("pk").and_then(Value::as_bool) == Some(true) {
            pk.push(column.clone());
        }
        defs.push(def);
    }
    let mut indices = Vec::new();
    for entry in table.get("indices").and_then(Value::as_array).cloned().unwrap_or_default() {
        let cols: Vec<String> = match &entry {
            Value::String(one) => vec![one.clone()],
            Value::Array(many) => many.iter().filter_map(|c| c.as_str().map(str::to_string)).collect(),
            _ => return Err(invalid("schema.json", format!("an index of {name} is neither a column nor a list"))),
        };
        if cols.is_empty() || cols.iter().any(|c| c == "tenant_id") {
            continue;
        }
        for col in &cols {
            if !defs.iter().any(|d| d.name == *col) {
                return Err(invalid("schema.json", format!("an index of {name} names the column {col}, which does not exist")));
            }
        }
        indices.push(cols);
    }
    let sync = if ctx.append.contains(name) {
        SyncClass::Append
    } else if ctx.derived.contains(name) {
        SyncClass::Derived
    } else {
        SyncClass::Rows
    };
    let audited = table.get("is_audited").and_then(Value::as_bool).unwrap_or(false);
    Ok((TableDef { name: name.to_string(), module: module.to_string(), columns: defs, pk, indices, sync, audited }, had_tenant))
}

fn column_of(
    table: &str,
    column: &str,
    spec: &Value,
    ctx: &Ctx<'_>,
    money_used: &mut BTreeSet<String>,
) -> Result<ColumnDef, RegistryError> {
    let key = format!("{table}.{column}");
    let ty = match spec.get("type").and_then(Value::as_str).unwrap_or("TEXT") {
        "TEXT" => ColType::Text,
        "INTEGER" => ColType::Integer,
        "REAL" => ColType::Real,
        "NUMERIC" | "DECIMAL(15,2)" => {
            if ctx.money.contains(&key) {
                money_used.insert(key.clone());
                ColType::Money
            } else {
                ColType::Real
            }
        }
        other => return Err(invalid("schema.json", format!("{key} has the type {other}, which the registry does not know"))),
    };
    if ctx.money.contains(&key) && ty != ColType::Money {
        return Err(invalid("money_columns.json", format!("{key} is listed as money but is not a NUMERIC column")));
    }
    let default = match spec.get("default") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(_) => return Err(invalid("schema.json", format!("the default of {key} is neither a text nor a number"))),
    };
    let fk = match spec.get("fk").and_then(Value::as_str) {
        None => None,
        Some(text) => {
            let (target, rest) = text
                .split_once('(')
                .ok_or_else(|| invalid("schema.json", format!("the foreign key of {key} is not written table(column)")))?;
            Some((target.trim().to_string(), rest.trim_end_matches(')').trim().to_string()))
        }
    };
    Ok(ColumnDef {
        name: column.to_string(),
        ty,
        not_null: spec.get("not_null").and_then(Value::as_bool).unwrap_or(false),
        unique: spec.get("unique").and_then(Value::as_bool).unwrap_or(false),
        default,
        fk,
        desc: spec.get("desc").and_then(Value::as_str).map(str::to_string),
    })
}

/// Every foreign key points at a column that exists and that is the primary key or unique. SQLite
/// refuses a write ("foreign key mismatch") when it does not.
fn check_foreign_keys(tables: &BTreeMap<String, TableDef>) -> Result<(), RegistryError> {
    for table in tables.values() {
        for column in &table.columns {
            let Some((target, target_column)) = &column.fk else { continue };
            // The old schema points every table at tenant_settings(tenant_id). Those columns went.
            let Some(target_table) = tables.get(target) else {
                return Err(invalid(
                    "schema.json",
                    format!("{}.{} points at the table {target}, which does not exist", table.name, column.name),
                ));
            };
            let Some(target_def) = target_table.columns.iter().find(|c| c.name == *target_column) else {
                return Err(invalid(
                    "schema.json",
                    format!("{}.{} points at {target}.{target_column}, which does not exist", table.name, column.name),
                ));
            };
            let single_pk = target_table.pk.len() == 1 && target_table.pk.first() == Some(target_column);
            if !single_pk && !target_def.unique {
                return Err(invalid(
                    "schema.json",
                    format!(
                        "{}.{} points at {target}.{target_column}, which is neither the primary key nor unique",
                        table.name, column.name
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The tables a table points at that are not placed yet (a table that points at itself is no
/// dependency of its own).
fn open_targets<'a>(table: &'a TableDef, tables: &BTreeMap<String, TableDef>, placed: &BTreeSet<&str>) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for column in &table.columns {
        if let Some((target, _)) = &column.fk {
            let open = *target != table.name && !placed.contains(target.as_str()) && tables.contains_key(target);
            if open && !out.contains(&target.as_str()) {
                out.push(target.as_str());
            }
        }
    }
    out
}

/// Whether `table` can reach itself through foreign keys to tables that are not placed yet.
fn on_cycle(table: &TableDef, tables: &BTreeMap<String, TableDef>, placed: &BTreeSet<&str>) -> bool {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut stack: Vec<&str> = open_targets(table, tables, placed);
    while let Some(name) = stack.pop() {
        if name == table.name {
            return true;
        }
        if !seen.insert(name) {
            continue;
        }
        if let Some(next) = tables.get(name) {
            stack.extend(open_targets(next, tables, placed));
        }
    }
    false
}

/// The order to create the tables in: a table after the tables its foreign keys point at. A cycle
/// (employees and users, invoices and credit notes) is broken at the first table by name that is on
/// a cycle: a table that only points at a cycle waits for it.
pub(super) fn create_order(tables: &BTreeMap<String, TableDef>) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut placed: BTreeSet<&str> = BTreeSet::new();
    let mut remaining: Vec<&TableDef> = tables.values().collect();
    while !remaining.is_empty() {
        let ready: Vec<&TableDef> = remaining
            .iter()
            .copied()
            .filter(|t| {
                t.columns.iter().all(|c| match &c.fk {
                    Some((target, _)) => *target == t.name || placed.contains(target.as_str()) || !tables.contains_key(target),
                    None => true,
                })
            })
            .collect();
        let step: Vec<&TableDef> = if ready.is_empty() {
            let cyclic = remaining.iter().copied().find(|t| on_cycle(t, tables, &placed));
            cyclic.or_else(|| remaining.first().copied()).into_iter().collect()
        } else {
            ready
        };
        for table in &step {
            placed.insert(table.name.as_str());
            order.push(table.name.clone());
        }
        let done: BTreeSet<&str> = step.iter().map(|t| t.name.as_str()).collect();
        remaining.retain(|t| !done.contains(t.name.as_str()));
    }
    order
}

fn sql_type(ty: ColType) -> &'static str {
    match ty {
        ColType::Text => "TEXT",
        ColType::Integer | ColType::Money => "INTEGER",
        ColType::Real => "REAL",
    }
}

/// `CREATE TABLE` of one table.
pub(super) fn create_table(table: &TableDef) -> String {
    let mut parts: Vec<String> = Vec::new();
    for column in &table.columns {
        let mut def = format!("{} {}", column.name, sql_type(column.ty));
        if column.not_null {
            def.push_str(" NOT NULL");
        }
        if column.unique {
            def.push_str(" UNIQUE");
        }
        if let Some(default) = &column.default {
            def.push_str(" DEFAULT ");
            def.push_str(default);
        }
        parts.push(def);
    }
    if !table.pk.is_empty() {
        parts.push(format!("PRIMARY KEY ({})", table.pk.join(", ")));
    }
    for column in &table.columns {
        if let Some((target, target_column)) = &column.fk {
            parts.push(format!("FOREIGN KEY ({}) REFERENCES {target}({target_column})", column.name));
        }
    }
    format!("CREATE TABLE IF NOT EXISTS {} ({})", table.name, parts.join(", "))
}

/// The name of the index of `table` on `columns`.
pub(super) fn index_name(table: &str, columns: &[String]) -> String {
    format!("idx_{table}_{}", columns.join("_"))
}

/// `CREATE INDEX` of one index.
pub(super) fn create_index(table: &str, columns: &[String]) -> String {
    format!("CREATE INDEX IF NOT EXISTS {} ON {table} ({})", index_name(table, columns), columns.join(", "))
}

// ---- the triggers of immutable.json ----

fn quoted_list(values: &[String]) -> String {
    values.iter().map(|v| format!("'{}'", v.replace('\'', "''"))).collect::<Vec<_>>().join(", ")
}

fn text_of(file: &str, spec: &Value, key: &str) -> Result<String, RegistryError> {
    spec.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| invalid(file, format!("an entry has no {key}")))
}

fn column_of_table<'a>(tables: &'a BTreeMap<String, TableDef>, table: &str, column: &str) -> Result<&'a ColumnDef, RegistryError> {
    let def = tables.get(table).ok_or_else(|| invalid("immutable.json", format!("the table {table} does not exist")))?;
    def.columns
        .iter()
        .find(|c| c.name == column)
        .ok_or_else(|| invalid("immutable.json", format!("the table {table} has no column {column}")))
}

fn abort(message: &str) -> String {
    format!("BEGIN SELECT RAISE(ABORT, '{}'); END", message.replace('\'', "''"))
}

fn trigger(name: String, table: &str, sql: String) -> DdlObject {
    DdlObject { kind: "trigger", name, table: table.to_string(), sql }
}

/// The columns of `locked_rows` that lock a row.
fn locked_columns_of(doc: &Value) -> Result<Vec<LockedColumn>, RegistryError> {
    const FILE: &str = "immutable.json";
    let mut out = Vec::new();
    for spec in doc.get("locked_rows").and_then(Value::as_array).cloned().unwrap_or_default() {
        out.push(LockedColumn {
            table: text_of(FILE, &spec, "table")?,
            column: text_of(FILE, &spec, "column")?,
            locked: string_list(FILE, &spec, "locked")?,
        });
    }
    Ok(out)
}

fn triggers_of(doc: &Value, tables: &BTreeMap<String, TableDef>) -> Result<Vec<DdlObject>, RegistryError> {
    const FILE: &str = "immutable.json";
    let mut out = Vec::new();
    for spec in doc.get("locked_rows").and_then(Value::as_array).cloned().unwrap_or_default() {
        let table = text_of(FILE, &spec, "table")?;
        let column = text_of(FILE, &spec, "column")?;
        column_of_table(tables, &table, &column)?;
        let locked = string_list(FILE, &spec, "locked")?;
        let finals = string_list(FILE, &spec, "final")?;
        let open = string_list(FILE, &spec, "open_columns")?;
        for c in &open {
            column_of_table(tables, &table, c)?;
        }
        let def = tables.get(&table).ok_or_else(|| invalid(FILE, format!("the table {table} does not exist")))?;
        let frozen: Vec<String> = def
            .columns
            .iter()
            .filter(|c| c.name != column && !open.contains(&c.name))
            .map(|c| format!("NEW.{0} IS NOT OLD.{0}", c.name))
            .collect();
        let mut changed = vec![format!("NEW.{column} NOT IN ({})", quoted_list(&locked))];
        changed.extend(frozen);
        let mut cond = format!("OLD.{column} IN ({}) AND ({})", quoted_list(&locked), changed.join(" OR "));
        if !finals.is_empty() {
            cond = format!("OLD.{column} IN ({}) OR ({cond})", quoted_list(&finals));
        }
        out.push(trigger(
            format!("azerp_{table}_locked_update"),
            &table,
            format!(
                "CREATE TRIGGER azerp_{table}_locked_update BEFORE UPDATE ON {table} WHEN {cond} {}",
                abort(&text_of(FILE, &spec, "update_message")?)
            ),
        ));
        out.push(trigger(
            format!("azerp_{table}_locked_delete"),
            &table,
            format!(
                "CREATE TRIGGER azerp_{table}_locked_delete BEFORE DELETE ON {table} WHEN OLD.{column} IN ({}) {}",
                quoted_list(&locked),
                abort(&text_of(FILE, &spec, "delete_message")?)
            ),
        ));
    }
    for spec in doc.get("locked_children").and_then(Value::as_array).cloned().unwrap_or_default() {
        let table = text_of(FILE, &spec, "table")?;
        let fk = text_of(FILE, &spec, "fk")?;
        let parent = text_of(FILE, &spec, "parent")?;
        let parent_column = text_of(FILE, &spec, "parent_column")?;
        column_of_table(tables, &table, &fk)?;
        column_of_table(tables, &parent, &parent_column)?;
        let parent_def = tables.get(&parent).ok_or_else(|| invalid(FILE, format!("the table {parent} does not exist")))?;
        let key = match parent_def.pk.as_slice() {
            [one] => one.clone(),
            _ => return Err(invalid(FILE, format!("the parent {parent} has no single-column primary key"))),
        };
        let locked = quoted_list(&string_list(FILE, &spec, "locked")?);
        let message = abort(&text_of(FILE, &spec, "message")?);
        let lookup = |row: &str| format!("(SELECT {parent_column} FROM {parent} WHERE {key} = {row}.{fk}) IN ({locked})");
        out.push(trigger(
            format!("azerp_{table}_locked_insert"),
            &table,
            format!("CREATE TRIGGER azerp_{table}_locked_insert BEFORE INSERT ON {table} WHEN {} {message}", lookup("NEW")),
        ));
        out.push(trigger(
            format!("azerp_{table}_locked_update"),
            &table,
            format!(
                "CREATE TRIGGER azerp_{table}_locked_update BEFORE UPDATE ON {table} WHEN {} OR {} {message}",
                lookup("OLD"),
                lookup("NEW")
            ),
        ));
        out.push(trigger(
            format!("azerp_{table}_locked_delete"),
            &table,
            format!("CREATE TRIGGER azerp_{table}_locked_delete BEFORE DELETE ON {table} WHEN {} {message}", lookup("OLD")),
        ));
    }
    for spec in doc.get("append_only").and_then(Value::as_array).cloned().unwrap_or_default() {
        let table = text_of(FILE, &spec, "table")?;
        if !tables.contains_key(&table) {
            return Err(invalid(FILE, format!("the table {table} does not exist")));
        }
        let message = abort(&text_of(FILE, &spec, "message")?);
        out.push(trigger(
            format!("azerp_{table}_append_only_update"),
            &table,
            format!("CREATE TRIGGER azerp_{table}_append_only_update BEFORE UPDATE ON {table} {message}"),
        ));
        out.push(trigger(
            format!("azerp_{table}_append_only_delete"),
            &table,
            format!("CREATE TRIGGER azerp_{table}_append_only_delete BEFORE DELETE ON {table} {message}"),
        ));
    }
    Ok(out)
}
