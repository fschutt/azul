//! The queries: `queries/*.json` become [`Statement`]s.
//!
//! The files come from the old ERP, with the fixes of `data/SCRUB.md`. The rules of the loader:
//!
//! - every placeholder is a named `:param` and every name is declared; a positional `?` is refused;
//! - a query marked `"template": true` is not loaded. The registry generates `<table>__get`,
//!   `__exists`, `__soft_delete`, `__delete` and `__list` for every table instead, and
//!   [`crate::registry::Registry::generic`] finds them by the old name;
//! - a query marked `"generated": "insert" | "update" | "delete"` has no SQL of its own. It is the
//!   generated statement of its table under the old name;
//! - `filters` (`{param, column, op}`, op is `eq`, `like`, `ge` or `le`) become predicates that
//!   stand after the literal `WHERE 1=1` of the SQL: `(:p IS NULL OR column = :p)`. Several
//!   filters of one parameter that all use `like` are one group: any column may match;
//! - `order_by` lists the columns a list may be sorted by (the statement has `sort_by` and
//!   `sort_order` parameters);
//! - a query of the type `select_one_with_many` becomes one statement for the parent and one
//!   statement `<name>__<child>` for each child list, all with the same parameters.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{generated, invalid, parse_file, sqltext};
use crate::registry::{
    ColType, DataSet, Filter, FilterOp, ParamDef, RegistryError, Statement, StmtKind, TableDef, WriteTarget,
};

/// What the query files give.
pub(super) struct Loaded {
    pub statements: Vec<Statement>,
    /// A template's old name and the suffix of the statement that replaces it.
    pub templates: BTreeMap<String, String>,
}

/// Loads every file of the data set under `queries/`.
pub(super) fn load(data: &DataSet, tables: &BTreeMap<String, TableDef>) -> Result<Loaded, RegistryError> {
    let mut names: Vec<&str> =
        data.files.iter().map(|(n, _)| n.as_str()).filter(|n| n.starts_with("queries/") && n.ends_with(".json")).collect();
    names.sort_unstable();
    let mut loaded = Loaded { statements: Vec::new(), templates: BTreeMap::new() };
    for file in names {
        let doc = parse_file(data, file)?;
        let modules = doc
            .get("queries")
            .and_then(|q| q.get("modules"))
            .and_then(Value::as_object)
            .ok_or_else(|| invalid(file, "there is no object queries.modules"))?;
        for list in modules.values() {
            let list = list.as_array().ok_or_else(|| invalid(file, "a module is not a list"))?;
            for item in list {
                for query in flatten(item) {
                    one(file, query, tables, &mut loaded)?;
                }
            }
        }
    }
    Ok(loaded)
}

/// The queries of a list entry. `common.json` has one entry that is no query: its groups are lists.
fn flatten(item: &Value) -> Vec<&Value> {
    if item.get("type").is_none() {
        if let Some(object) = item.as_object() {
            let mut out = Vec::new();
            for value in object.values() {
                if let Some(list) = value.as_array() {
                    out.extend(list.iter());
                }
            }
            return out;
        }
    }
    vec![item]
}

pub(super) fn template_suffix(name: &str) -> Option<&'static str> {
    match name {
        "generic_get_by_id" => Some("get"),
        "generic_check_existence_by_id" => Some("exists"),
        "generic_soft_delete_by_id" => Some("soft_delete"),
        "generic_hard_delete_by_id" => Some("delete"),
        "ui_helper_get_list_for_select" => Some("list"),
        _ => None,
    }
}

fn one(file: &str, q: &Value, tables: &BTreeMap<String, TableDef>, loaded: &mut Loaded) -> Result<(), RegistryError> {
    let name = q.get("name").and_then(Value::as_str).ok_or_else(|| invalid(file, "a query has no name"))?.to_string();
    if q.get("template").and_then(Value::as_bool) == Some(true) {
        let suffix = template_suffix(&name).ok_or_else(|| invalid(file, format!("{name}: no statement replaces this template")))?;
        loaded.templates.insert(name, suffix.to_string());
        return Ok(());
    }
    let table: Option<&TableDef> = match q.get("table").and_then(Value::as_str) {
        Some(t) => Some(tables.get(t).ok_or_else(|| invalid(file, format!("{name}: the table {t} does not exist")))?),
        None => None,
    };
    if let Some(op) = q.get("generated").and_then(Value::as_str) {
        let def = table.ok_or_else(|| invalid(file, format!("{name}: a generated statement needs a table")))?;
        let stmt = generated::stub(def, op, &name)
            .ok_or_else(|| invalid(file, format!("{name}: the table {} has no generated {op}", def.name)))?;
        loaded.statements.push(stmt);
        return Ok(());
    }
    let kind_text = q.get("type").and_then(Value::as_str).ok_or_else(|| invalid(file, format!("{name}: the query has no type")))?;
    let params = params_of(file, &name, q, table, tables)?;
    let filters = filters_of(file, &name, q, &params)?;
    let order_by: Vec<String> = q
        .get("order_by")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let shape = Shape { file, name: &name, q, table, tables, params: &params, filters: &filters, order_by: &order_by };
    match kind_text {
        "select" => loaded.statements.push(shape.statement(&name, StmtKind::Read, one_sql(file, &name, q)?, &[])?),
        "select_one" => loaded.statements.push(shape.statement(&name, StmtKind::ReadOne, one_sql(file, &name, q)?, &[])?),
        "insert" | "update" | "delete" | "insert_or_update" => {
            loaded.statements.push(shape.statement(&name, StmtKind::Write, one_sql(file, &name, q)?, &[])?);
        }
        "insert_batch" => loaded.statements.push(shape.statement(&name, StmtKind::Batch, one_sql(file, &name, q)?, &[])?),
        "static_list" => loaded.statements.push(shape.statement(&name, StmtKind::Static, Vec::new(), &[])?),
        "transaction" => {
            let steps = q.get("steps").and_then(Value::as_array).ok_or_else(|| invalid(file, format!("{name}: a transaction has no steps")))?;
            let mut sqls = Vec::new();
            let mut step_tables = Vec::new();
            for step in steps {
                sqls.push(
                    step.get("sql")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid(file, format!("{name}: a step has no sql")))?
                        .to_string(),
                );
                step_tables.push(step.get("table").and_then(Value::as_str).map(str::to_string));
            }
            loaded.statements.push(shape.statement(&name, StmtKind::Transaction, sqls, &step_tables)?);
        }
        "select_one_with_many" => {
            let (parent, children) = with_many(file, &name, q)?;
            loaded.statements.push(shape.statement(&name, StmtKind::ReadOne, vec![parent], &[])?);
            for (child, sql) in children {
                loaded.statements.push(shape.statement(&format!("{name}__{child}"), StmtKind::Read, vec![sql], &[])?);
            }
        }
        other => return Err(invalid(file, format!("{name}: the type {other} is not known"))),
    }
    Ok(())
}

fn one_sql(file: &str, name: &str, q: &Value) -> Result<Vec<String>, RegistryError> {
    let sql = q.get("sql").and_then(Value::as_str).ok_or_else(|| invalid(file, format!("{name}: the query has no sql")))?;
    Ok(vec![sql.to_string()])
}

/// The parent SQL and the `(child name, SQL)` list of a `select_one_with_many`.
fn with_many(file: &str, name: &str, q: &Value) -> Result<(String, Vec<(String, String)>), RegistryError> {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let (parent, children) = match q.get("sql") {
        Some(sql) if sql.is_object() => (text(sql.get("parent")), sql.get("children")),
        _ => (text(q.get("parent").and_then(|p| p.get("sql"))), q.get("children")),
    };
    let parent = parent.ok_or_else(|| invalid(file, format!("{name}: the parent has no sql")))?;
    let mut out = Vec::new();
    match children {
        Some(Value::String(sql)) => out.push(("children".to_string(), sql.clone())),
        Some(Value::Object(map)) => {
            if let Some(sql) = map.get("sql").and_then(Value::as_str) {
                out.push(("children".to_string(), sql.to_string()));
            } else {
                for (child, sql) in map {
                    let sql = sql.as_str().ok_or_else(|| invalid(file, format!("{name}: the child {child} has no sql")))?;
                    out.push((child.clone(), sql.to_string()));
                }
            }
        }
        _ => return Err(invalid(file, format!("{name}: the children have no sql"))),
    }
    Ok((parent, out))
}

fn numeric_type(name: &str, table: Option<&TableDef>, tables: &BTreeMap<String, TableDef>) -> ColType {
    if let Some(column) = table.and_then(|t| t.columns.iter().find(|c| c.name == name)) {
        return if column.ty == ColType::Money { ColType::Money } else { ColType::Real };
    }
    let mut seen = tables.values().flat_map(|t| t.columns.iter()).filter(|c| c.name == name).map(|c| c.ty).peekable();
    if seen.peek().is_some() && seen.all(|ty| ty == ColType::Money) {
        ColType::Money
    } else {
        ColType::Real
    }
}

fn params_of(
    file: &str,
    name: &str,
    q: &Value,
    table: Option<&TableDef>,
    tables: &BTreeMap<String, TableDef>,
) -> Result<Vec<ParamDef>, RegistryError> {
    let mut out: Vec<ParamDef> = Vec::new();
    for p in q.get("params").and_then(Value::as_array).cloned().unwrap_or_default() {
        let pname = p.get("name").and_then(Value::as_str).ok_or_else(|| invalid(file, format!("{name}: a parameter has no name")))?;
        if out.iter().any(|d| d.name == pname) {
            return Err(invalid(file, format!("{name}: the parameter {pname} is declared twice")));
        }
        let ty = match p.get("sql_type").and_then(Value::as_str).unwrap_or("TEXT") {
            "TEXT" => ColType::Text,
            "INTEGER" | "BOOLEAN" => ColType::Integer,
            "NUMERIC" | "DECIMAL(15,2)" => numeric_type(pname, table, tables),
            "MONEY" => ColType::Money,
            other if other.starts_with("ARRAY") || other.ends_with("[]") => ColType::Text,
            other => return Err(invalid(file, format!("{name}: the parameter {pname} has the type {other}, which is not known"))),
        };
        let default = p.get("default").filter(|v| !v.is_null()).cloned();
        let optional = p.get("is_optional").and_then(Value::as_bool).unwrap_or(false) || default.is_some();
        out.push(ParamDef { name: pname.to_string(), ty, optional, default });
    }
    Ok(out)
}

fn filters_of(file: &str, name: &str, q: &Value, params: &[ParamDef]) -> Result<Vec<Filter>, RegistryError> {
    let mut out = Vec::new();
    for f in q.get("filters").and_then(Value::as_array).cloned().unwrap_or_default() {
        let text = |key: &str| {
            f.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| invalid(file, format!("{name}: a filter has no {key}")))
        };
        let param = text("param")?;
        let column = text("column")?;
        let op = match text("op")?.as_str() {
            "eq" => FilterOp::Eq,
            "like" => FilterOp::Like,
            "ge" => FilterOp::Ge,
            "le" => FilterOp::Le,
            other => return Err(invalid(file, format!("{name}: the filter operator {other} is not known"))),
        };
        if !params.iter().any(|p| p.name == param) {
            return Err(invalid(file, format!("{name}: the filter parameter {param} is not declared")));
        }
        out.push(Filter { param, column, op });
    }
    Ok(out)
}

/// The predicates of the filters, joined by `AND`, without a leading `AND`.
pub(super) fn predicates(filters: &[Filter]) -> Result<String, String> {
    let mut order: Vec<&str> = Vec::new();
    for f in filters {
        if !order.contains(&f.param.as_str()) {
            order.push(f.param.as_str());
        }
    }
    let mut parts = Vec::new();
    for p in order {
        let group: Vec<&Filter> = filters.iter().filter(|f| f.param == p).collect();
        if group.iter().all(|f| f.op == FilterOp::Like) {
            let likes: Vec<String> = group.iter().map(|f| format!("{} LIKE '%' || :{p} || '%'", f.column)).collect();
            parts.push(format!("(:{p} IS NULL OR :{p} = '' OR ({}))", likes.join(" OR ")));
        } else if let [one] = group.as_slice() {
            let op = match one.op {
                FilterOp::Eq => "=",
                FilterOp::Ge => ">=",
                FilterOp::Le => "<=",
                FilterOp::Like => "LIKE",
            };
            parts.push(format!("(:{p} IS NULL OR {} {op} :{p})", one.column));
        } else {
            return Err(format!("the parameter {p} is used with different operators"));
        }
    }
    Ok(parts.join(" AND "))
}

/// The SQL with the predicates of `filters` after its literal `WHERE 1=1`.
pub(super) fn inject_filters(file: &str, name: &str, sql: &str, filters: &[Filter]) -> Result<String, RegistryError> {
    if filters.is_empty() {
        return Ok(sql.to_string());
    }
    let at = sqltext::top_level_keyword(sql, "WHERE")
        .into_iter()
        .find(|pos| sql.get(*pos..*pos + 9).is_some_and(|w| w.eq_ignore_ascii_case("WHERE 1=1")))
        .ok_or_else(|| invalid(file, format!("{name}: a statement with filters needs the literal WHERE 1=1")))?;
    let predicate = predicates(filters).map_err(|why| invalid(file, format!("{name}: {why}")))?;
    let cut = at + 9;
    Ok(format!("{} AND {predicate}{}", sql.get(..cut).unwrap_or_default(), sql.get(cut..).unwrap_or_default()))
}

/// What a query's parts have in common.
struct Shape<'a> {
    file: &'a str,
    name: &'a str,
    q: &'a Value,
    table: Option<&'a TableDef>,
    tables: &'a BTreeMap<String, TableDef>,
    params: &'a [ParamDef],
    filters: &'a [Filter],
    order_by: &'a [String],
}

impl Shape<'_> {
    fn statement(
        &self,
        name: &str,
        kind: StmtKind,
        mut sql: Vec<String>,
        step_tables: &[Option<String>],
    ) -> Result<Statement, RegistryError> {
        let (file, qname) = (self.file, self.name);
        if let Some(first) = sql.first().cloned() {
            if !self.filters.is_empty() {
                sql[0] = inject_filters(file, name, &first, self.filters)?;
            }
        }
        for text in &sql {
            if sqltext::has_positional(text) {
                return Err(invalid(file, format!("{name}: a positional ? is not accepted, name the parameter")));
            }
            if text.contains("${") {
                return Err(invalid(file, format!("{name}: a template placeholder is left in the SQL")));
            }
            for used in sqltext::named_placeholders(text) {
                let declared = self.params.iter().any(|p| p.name == used);
                let flag = used.strip_suffix("__set").is_some_and(|base| self.params.iter().any(|p| p.name == base));
                if !declared && !flag {
                    return Err(invalid(file, format!("{name}: the SQL uses :{used}, which the statement does not declare")));
                }
            }
        }
        if !self.order_by.is_empty() {
            let has_sort = self.params.iter().any(|p| p.name == "sort_by") && self.params.iter().any(|p| p.name == "sort_order");
            let has_order = sql.first().is_some_and(|s| !sqltext::top_level_keyword(s, "ORDER").is_empty());
            if !has_sort || !has_order {
                return Err(invalid(file, format!("{qname}: order_by needs the parameters sort_by and sort_order and an ORDER BY")));
            }
        }
        let returns = match kind {
            StmtKind::Read | StmtKind::ReadOne => {
                let star = self
                    .q
                    .get("returns")
                    .and_then(|r| r.get("schema_ref"))
                    .and_then(Value::as_str)
                    .and_then(|t| self.tables.get(t))
                    .or(self.table);
                sql.first().map(|s| returned_columns(s, star)).unwrap_or_default()
            }
            StmtKind::Transaction => {
                let last_select = sql.iter().rev().find(|s| sqltext::returns_rows(s));
                match last_select {
                    Some(s) => returned_columns(s, self.table),
                    None => vec!["changes".to_string()],
                }
            }
            StmtKind::Write | StmtKind::Batch => vec!["changes".to_string()],
            StmtKind::Static => Vec::new(),
        };
        let writes = writes_of(&sql, step_tables, self.table.map(|t| t.name.as_str()), kind, self.params, self.tables);
        Ok(Statement {
            name: name.to_string(),
            kind,
            table: self.table.map(|t| t.name.clone()),
            sql,
            params: self.params.to_vec(),
            filters: self.filters.to_vec(),
            order_by: self.order_by.to_vec(),
            returns,
            writes,
        })
    }
}

/// The names of the columns a SELECT returns, read from its select list. A `*` is the columns of
/// `star`, when there is one.
pub(super) fn returned_columns(sql: &str, star: Option<&TableDef>) -> Vec<String> {
    let Some(select) = sqltext::top_level_keyword(sql, "SELECT").first().copied() else { return Vec::new() };
    let Some(from) = sqltext::top_level_keyword(sql, "FROM").into_iter().find(|p| *p > select) else { return Vec::new() };
    let mut list = sql.get(select + 6..from).unwrap_or_default().trim();
    if list.to_ascii_uppercase().starts_with("DISTINCT ") {
        list = list.get(9..).unwrap_or_default().trim();
    }
    let mut out = Vec::new();
    for item in sqltext::split_top_level(list, b',') {
        let item = item.trim();
        if item == "*" || item.ends_with(".*") {
            if let Some(table) = star {
                out.extend(table.columns.iter().map(|c| c.name.clone()));
            }
            continue;
        }
        let alias_at = sqltext::top_level_keyword(item, "AS").last().copied();
        let name = match alias_at {
            Some(at) => item.get(at + 2..).unwrap_or_default().trim().trim_matches(|c: char| c == '\'' || c == '"' || c == '`').to_string(),
            None if item.contains('(') || item.contains(' ') => item.to_string(),
            None => item.rsplit('.').next().unwrap_or(item).to_string(),
        };
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

// ---- the rows a write touches ----

fn ident_prefix(text: &str) -> String {
    text.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
}

fn param_of_expression(expr: &str, arrays: &[String], params: &[ParamDef]) -> Option<String> {
    let mut e = expr.trim();
    if e.to_ascii_uppercase().starts_with("COALESCE(") {
        let open = e.find('(')?;
        let close = sqltext::matching_paren(e, open)?;
        e = sqltext::split_top_level(e.get(open + 1..close)?, b',').first()?.trim();
    }
    if let Some(rest) = e.strip_prefix(':') {
        let name = ident_prefix(rest);
        return params.iter().any(|p| p.name == name).then_some(name);
    }
    if let Some(rest) = e.strip_prefix("json_extract(value, '$.") {
        let key = ident_prefix(rest);
        if !key.is_empty() && arrays.len() == 1 {
            return Some(format!("{}[].{key}", arrays.first()?));
        }
    }
    None
}

fn insert_pk_params(sql: &str, table: &TableDef, params: &[ParamDef]) -> Option<Vec<String>> {
    let open = sql.find('(')?;
    let close = sqltext::matching_paren(sql, open)?;
    let columns: Vec<&str> = sql.get(open + 1..close)?.split(',').map(str::trim).collect();
    let rest = sql.get(close + 1..)?.trim_start();
    let rest_at = sql.len() - rest.len();
    let upper = rest.to_ascii_uppercase();
    let values: String = if upper.starts_with("VALUES") {
        let vopen = rest_at + rest.find('(')?;
        let vclose = sqltext::matching_paren(sql, vopen)?;
        sql.get(vopen + 1..vclose)?.to_string()
    } else if upper.starts_with("SELECT") {
        let start = rest_at + 6;
        let from = sqltext::top_level_keyword(sql, "FROM").into_iter().find(|p| *p > start)?;
        sql.get(start..from)?.to_string()
    } else {
        return None;
    };
    let exprs = sqltext::split_top_level(&values, b',');
    let arrays = sqltext::json_each_params(sql);
    let mut out = Vec::new();
    for key in &table.pk {
        let at = columns.iter().position(|c| *c == key.as_str())?;
        out.push(param_of_expression(exprs.get(at)?, &arrays, params)?);
    }
    Some(out)
}

fn where_pk_params(sql: &str, table: &TableDef, params: &[ParamDef]) -> Option<Vec<String>> {
    let w = sqltext::top_level_keyword(sql, "WHERE").first().copied()?;
    let cond = sql.get(w + 5..)?;
    let mut segments: Vec<&str> = Vec::new();
    let mut last = 0;
    for at in sqltext::top_level_keyword(cond, "AND") {
        segments.push(cond.get(last..at)?);
        last = at + 3;
    }
    segments.push(cond.get(last..)?);
    let mut out = Vec::new();
    for key in &table.pk {
        let found = segments.iter().find_map(|segment| {
            let (lhs, rhs) = segment.split_once('=')?;
            let column = lhs.trim().rsplit('.').next()?;
            if column != key.as_str() {
                return None;
            }
            let name = ident_prefix(rhs.trim().strip_prefix(':')?);
            params.iter().any(|p| p.name == name).then_some(name)
        })?;
        out.push(found);
    }
    Some(out)
}

fn writes_of(
    sqls: &[String],
    step_tables: &[Option<String>],
    table: Option<&str>,
    kind: StmtKind,
    params: &[ParamDef],
    tables: &BTreeMap<String, TableDef>,
) -> Vec<WriteTarget> {
    if !matches!(kind, StmtKind::Write | StmtKind::Batch | StmtKind::Transaction) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, sql) in sqls.iter().enumerate() {
        let name = step_tables.get(i).cloned().flatten().or_else(|| table.map(str::to_string));
        let Some(name) = name else { continue };
        let Some(def) = tables.get(&name) else { continue };
        if def.pk.is_empty() {
            continue;
        }
        let upper = sql.trim_start().to_ascii_uppercase();
        let pk = if upper.starts_with("INSERT") {
            insert_pk_params(sql, def, params)
        } else if upper.starts_with("UPDATE") || upper.starts_with("DELETE") {
            where_pk_params(sql, def, params)
        } else {
            None
        };
        if let Some(pk_params) = pk {
            out.push(WriteTarget { table: name, pk_params });
        }
    }
    out
}

#[cfg(test)]
#[path = "queries_test.rs"]
mod queries_test;
