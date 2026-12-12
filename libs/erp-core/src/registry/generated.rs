//! The statements the registry generates for every table, named `<table>__<op>`:
//!
//! | op | kind | what it does |
//! |---|---|---|
//! | `get` | ReadOne | the row of a primary key |
//! | `exists` | ReadOne | one row with `found = 1`, or none |
//! | `list` | Read | a filtered, sorted page: equality filters per column, `q` over the text columns; a column that holds a secret (hash, token, password) is left out |
//! | `count` | ReadOne | the same filters, one row `total` |
//! | `all` | Read | every row by primary key (the scene dump) |
//! | `insert` | Write | a row; a column left out takes its default (a NULL for a NOT NULL column with a default does too) |
//! | `update` | Write | the columns that are given; the others keep their value |
//! | `delete` | Write | the row of a primary key |
//! | `soft_delete` | Write | `is_active = 0`, for a table that has the column |
//!
//! `update` (and `insert`, for a nullable column with a default) names a hidden flag for the column, `:<column>__set`. The database layer binds it to
//! 1 when the caller gave the column (a NULL included) and to 0 when not, so that an update can set
//! a column to NULL and can leave another alone in one statement.

use serde_json::Value;

use super::queries;
use crate::registry::{ColType, ColumnDef, Filter, FilterOp, ParamDef, Statement, StmtKind, TableDef, WriteTarget};

const SENSITIVE: [&str; 7] = ["hash", "secret", "token", "password", "credential", "mfa", "key_material"];
const LONG_TEXT: [&str; 8] = ["description", "notes", "desc", "comment", "body", "content", "details", "address_text"];
const NOT_SEARCHED: [&str; 4] = ["id", "status", "type", "currency"];
const NOT_SEARCHED_SUFFIX: [&str; 6] = ["_id", "_at", "_date", "_on", "_json", "_values"];
const MAX_SEARCHED: usize = 8;

fn sensitive(name: &str) -> bool {
    SENSITIVE.iter().any(|s| name.contains(*s))
}

/// Whether a list offers an equality filter on the column.
fn filterable(column: &ColumnDef) -> bool {
    let name = column.name.as_str();
    !sensitive(name) && !LONG_TEXT.contains(&name) && !name.ends_with("_json") && !name.ends_with("_values")
}

/// The text columns the filter box `q` searches.
fn searched(table: &TableDef) -> Vec<&ColumnDef> {
    table
        .columns
        .iter()
        .filter(|c| {
            let name = c.name.as_str();
            c.ty == ColType::Text
                && !sensitive(name)
                && !NOT_SEARCHED.contains(&name)
                && !NOT_SEARCHED_SUFFIX.iter().any(|s| name.ends_with(*s))
                && !name.ends_with("_url")
        })
        .take(MAX_SEARCHED)
        .collect()
}

fn column_list(table: &TableDef) -> String {
    table.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn where_pk(table: &TableDef) -> String {
    table.pk.iter().map(|k| format!("{k} = :{k}")).collect::<Vec<_>>().join(" AND ")
}

fn pk_params(table: &TableDef) -> Vec<ParamDef> {
    table
        .pk
        .iter()
        .map(|k| {
            let ty = table.columns.iter().find(|c| c.name == *k).map_or(ColType::Text, |c| c.ty);
            ParamDef { name: k.clone(), ty, optional: false, default: None }
        })
        .collect()
}

fn write_target(table: &TableDef) -> Vec<WriteTarget> {
    vec![WriteTarget { table: table.name.clone(), pk_params: table.pk.clone() }]
}

fn base(table: &TableDef, op: &str, kind: StmtKind, sql: String, params: Vec<ParamDef>) -> Statement {
    let returns = match kind {
        StmtKind::Write | StmtKind::Batch | StmtKind::Transaction => vec!["changes".to_string()],
        _ => Vec::new(),
    };
    Statement {
        name: format!("{}__{op}", table.name),
        kind,
        table: Some(table.name.clone()),
        sql: vec![sql],
        params,
        filters: Vec::new(),
        order_by: Vec::new(),
        returns,
        writes: Vec::new(),
    }
}

fn names(table: &TableDef) -> Vec<String> {
    table.columns.iter().map(|c| c.name.clone()).collect()
}

/// The filters of `list` and `count`, and the parameters that carry them.
fn list_filters(table: &TableDef) -> (Vec<Filter>, Vec<ParamDef>) {
    let mut filters = Vec::new();
    let mut params = Vec::new();
    for column in table.columns.iter().filter(|c| filterable(c)) {
        filters.push(Filter { param: column.name.clone(), column: column.name.clone(), op: FilterOp::Eq });
        params.push(ParamDef { name: column.name.clone(), ty: column.ty, optional: true, default: None });
    }
    let search = searched(table);
    if !search.is_empty() {
        for column in search {
            filters.push(Filter { param: "q".to_string(), column: column.name.clone(), op: FilterOp::Like });
        }
        params.push(ParamDef { name: "q".to_string(), ty: ColType::Text, optional: true, default: None });
    }
    (filters, params)
}

fn with_filters(statement: &mut Statement, filters: Vec<Filter>) {
    if let Some(first) = statement.sql.first().cloned() {
        if let Ok(sql) = queries::inject_filters("generated", &statement.name, &first, &filters) {
            statement.sql = vec![sql];
        }
    }
    statement.filters = filters;
}

/// Every generated statement of `table`.
pub(super) fn all(table: &TableDef) -> Vec<Statement> {
    let mut out = Vec::new();
    let cols = column_list(table);
    let has_pk = !table.pk.is_empty();
    let order = if has_pk { table.pk.join(", ") } else { "rowid".to_string() };

    if has_pk {
        let mut get = base(table, "get", StmtKind::ReadOne, format!("SELECT {cols} FROM {} WHERE {}", table.name, where_pk(table)), pk_params(table));
        get.returns = names(table);
        out.push(get);
        let mut exists = base(
            table,
            "exists",
            StmtKind::ReadOne,
            format!("SELECT 1 AS found FROM {} WHERE {} LIMIT 1", table.name, where_pk(table)),
            pk_params(table),
        );
        exists.returns = vec!["found".to_string()];
        out.push(exists);
    }

    // A list is for screens: it leaves out a column that holds a secret.
    let shown: Vec<&str> = table.columns.iter().filter(|c| !sensitive(&c.name)).map(|c| c.name.as_str()).collect();
    let (filters, mut params) = list_filters(table);
    let mut list = base(
        table,
        "list",
        StmtKind::Read,
        format!("SELECT {} FROM {} WHERE 1=1 ORDER BY {order} LIMIT :limit OFFSET :offset", shown.join(", "), table.name),
        Vec::new(),
    );
    params.push(ParamDef { name: "limit".to_string(), ty: ColType::Integer, optional: true, default: Some(Value::from(100)) });
    params.push(ParamDef { name: "offset".to_string(), ty: ColType::Integer, optional: true, default: Some(Value::from(0)) });
    params.push(ParamDef { name: "sort_by".to_string(), ty: ColType::Text, optional: true, default: None });
    params.push(ParamDef { name: "sort_order".to_string(), ty: ColType::Text, optional: true, default: Some(Value::from("ASC")) });
    list.params = params;
    list.returns = shown.iter().map(|c| (*c).to_string()).collect();
    list.order_by = table.columns.iter().filter(|c| !sensitive(&c.name)).map(|c| c.name.clone()).collect();
    with_filters(&mut list, filters.clone());
    out.push(list);

    let (count_filters, count_params) = list_filters(table);
    let mut count = base(table, "count", StmtKind::ReadOne, format!("SELECT COUNT(*) AS total FROM {} WHERE 1=1", table.name), count_params);
    count.returns = vec!["total".to_string()];
    with_filters(&mut count, count_filters);
    out.push(count);

    let mut dump = base(table, "all", StmtKind::Read, format!("SELECT {cols} FROM {} ORDER BY {order}", table.name), Vec::new());
    dump.returns = names(table);
    out.push(dump);

    // insert
    let values: Vec<String> = table
        .columns
        .iter()
        .map(|c| match (&c.default, c.not_null) {
            (Some(default), true) => format!("COALESCE(:{}, {default})", c.name),
            (Some(default), false) => format!("CASE WHEN :{0}__set = 1 THEN :{0} ELSE {default} END", c.name),
            (None, _) => format!(":{}", c.name),
        })
        .collect();
    let insert_params: Vec<ParamDef> = table
        .columns
        .iter()
        .map(|c| ParamDef {
            name: c.name.clone(),
            ty: c.ty,
            optional: !table.pk.contains(&c.name) && (!c.not_null || c.default.is_some()),
            default: None,
        })
        .collect();
    let mut insert = base(
        table,
        "insert",
        StmtKind::Write,
        format!("INSERT INTO {} ({cols}) VALUES ({})", table.name, values.join(", ")),
        insert_params,
    );
    if has_pk {
        insert.writes = write_target(table);
    }
    out.push(insert);

    if has_pk {
        // update
        let others: Vec<&ColumnDef> = table.columns.iter().filter(|c| !table.pk.contains(&c.name)).collect();
        if !others.is_empty() {
            let sets: Vec<String> = others
                .iter()
                .map(|c| {
                    let keep = if c.name == "updated_at" { "CURRENT_TIMESTAMP" } else { c.name.as_str() };
                    format!("{0} = CASE WHEN :{0}__set = 1 THEN :{0} ELSE {keep} END", c.name)
                })
                .collect();
            let mut params = pk_params(table);
            params.extend(others.iter().map(|c| ParamDef { name: c.name.clone(), ty: c.ty, optional: true, default: None }));
            let mut update = base(
                table,
                "update",
                StmtKind::Write,
                format!("UPDATE {} SET {} WHERE {}", table.name, sets.join(", "), where_pk(table)),
                params,
            );
            update.writes = write_target(table);
            out.push(update);
        }
        // delete
        let mut delete =
            base(table, "delete", StmtKind::Write, format!("DELETE FROM {} WHERE {}", table.name, where_pk(table)), pk_params(table));
        delete.writes = write_target(table);
        out.push(delete);
        // soft delete
        if table.columns.iter().any(|c| c.name == "is_active") {
            let touch = if table.columns.iter().any(|c| c.name == "updated_at") { ", updated_at = CURRENT_TIMESTAMP" } else { "" };
            let mut soft = base(
                table,
                "soft_delete",
                StmtKind::Write,
                format!("UPDATE {} SET is_active = 0{touch} WHERE {}", table.name, where_pk(table)),
                pk_params(table),
            );
            soft.writes = write_target(table);
            out.push(soft);
        }
    }
    out
}

/// The generated statement `op` of `table` under the name `name`: what a query of the old data that
/// is only a stub (`"generated": "insert"`) becomes.
pub(super) fn stub(table: &TableDef, op: &str, name: &str) -> Option<Statement> {
    let wanted = format!("{}__{op}", table.name);
    let mut found = all(table).into_iter().find(|s| s.name == wanted)?;
    found.name = name.to_string();
    Some(found)
}

#[cfg(test)]
#[path = "generated_test.rs"]
mod generated_test;
