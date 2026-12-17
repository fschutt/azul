//! The local database: AzERP's tables in a file of this device, on turso (pure Rust SQLite).
//!
//! [`LocalDb`] opens the file (or a database in memory), creates the tables, the indices and the
//! triggers of the registry that are not there yet, switches foreign keys on and runs the
//! registered statements. The remote database of design section 3.4 is a second implementation of
//! [`crate::db::ErpDb`] later; the screens do not change for it.
//!
//! How a statement runs:
//!
//! 1. The SQL of the registry names its placeholders (`:name`). The database numbers them once, when
//!    it opens (`?1`, `?2`, ...), and binds the values by position. The caller never writes SQL.
//! 2. The arguments are checked against the declared parameters: an unknown name, a name given
//!    twice, a missing required argument, a value of the wrong type, a text over the cap and too
//!    many arguments are a [`DbError::BadArgument`] with a sentence. A text for a number is parsed
//!    (`"12"` is 12). An amount must be a whole number of minor units. A parameter that is left out
//!    takes its default, or NULL when it is optional. `limit` defaults to the row cap and `offset`
//!    to 0.
//! 3. A list with `order_by` takes `sort_by` and `sort_order`. The column must be on the list of the
//!    statement. The ORDER BY of the SQL is replaced by it. Nothing a caller typed reaches the SQL.
//! 4. A query returns at most `max_rows` rows: more is [`DbError::TooManyRows`]. A write returns one
//!    row `changes`. A transaction statement runs its steps in one transaction and returns the rows
//!    of its last query step, or `changes`.
//!
//! One connection serves all callers: a `Mutex` runs one call at a time, a whole transaction
//! included. Turso's futures complete without a reactor, so they are driven by a busy-polling
//! `block_on`, as the vault and the query cache of azlin-storage do. A panic of the engine is an
//! error of the call.
//!
//! The error of a refused write names the constraint or the trigger and never holds a value.
//!
//! lane L1: owns this file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use turso::{params::Params, Builder, Connection, Database, Value};

use crate::db::{DbError, ErpDb, Limits, Rows, Touched, Tx, Val};
use crate::limits;
use crate::registry::sqltext::{self, Numbered};
use crate::registry::{ColType, ParamDef, Registry, Statement, StmtKind};

/// Runs one of turso's futures to its end on this thread.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut context) {
            return out;
        }
        std::hint::spin_loop();
    }
}

/// A panic of the engine is an error of the call.
fn guard<T>(f: impl FnOnce() -> T) -> Result<T, DbError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| DbError::Sql("the database engine stopped on an internal error".to_string()))
}

fn map_error(error: turso::Error) -> DbError {
    use turso::Error as E;
    let text = error.to_string();
    if text.to_ascii_lowercase().contains("constraint failed") {
        return DbError::Constraint(text);
    }
    if let Some(at) = text.find("azerp:") {
        // A trigger of data/immutable.json refused the change.
        return DbError::Constraint(text.get(at + "azerp:".len()..).unwrap_or_default().trim().to_string());
    }
    match error {
        E::Constraint(message) => DbError::Constraint(message),
        E::Busy(_) | E::BusySnapshot(_) => DbError::Busy,
        E::Readonly(_) => DbError::ReadOnly,
        _ => DbError::Sql(text),
    }
}

fn value_of(value: &Val) -> Value {
    match value {
        Val::Null => Value::Null,
        Val::Int(i) => Value::Integer(*i),
        Val::Real(r) => Value::Real(*r),
        Val::Text(t) => Value::Text(t.clone()),
        Val::Blob(b) => Value::Blob(b.clone()),
    }
}

fn val_of(value: Value) -> Val {
    match value {
        Value::Null => Val::Null,
        Value::Integer(i) => Val::Int(i),
        Value::Real(r) => Val::Real(r),
        Value::Text(t) => Val::Text(t),
        Value::Blob(b) => Val::Blob(b),
    }
}

/// The connection and the database it belongs to. The connection is dropped first.
struct Engine {
    conn: Connection,
    _db: Database,
}

/// What a query gave: the column names, the rows, and whether there were more rows than the cap.
type Fetched = (Vec<String>, Vec<Vec<Val>>, bool);

impl Engine {
    fn open(path: &str) -> Result<Engine, DbError> {
        let db = guard(|| block_on(Builder::new_local(path).build()))?.map_err(map_error)?;
        let conn = db.connect().map_err(map_error)?;
        Ok(Engine { conn, _db: db })
    }

    fn execute(&self, sql: &str, values: Vec<Value>) -> Result<u64, DbError> {
        guard(|| block_on(self.conn.execute(sql, Params::Positional(values))))?.map_err(map_error)
    }

    fn query(&self, sql: &str, values: Vec<Value>, cap: Option<usize>) -> Result<Fetched, DbError> {
        let fetched = guard(|| -> Result<Fetched, turso::Error> {
            let mut rows = block_on(self.conn.query(sql, Params::Positional(values)))?;
            let columns = rows.column_names();
            let mut out: Vec<Vec<Val>> = Vec::new();
            let mut over = false;
            while let Some(row) = block_on(rows.next())? {
                if cap.is_some_and(|cap| out.len() >= cap) {
                    over = true;
                    break;
                }
                out.push((0..row.column_count()).map(|i| val_of(row.get_value(i).unwrap_or(Value::Null))).collect());
            }
            Ok((columns, out, over))
        })?;
        fetched.map_err(map_error)
    }

    fn prepare(&self, sql: &str) -> Result<(), DbError> {
        guard(|| block_on(self.conn.prepare(sql)).map(|_| ()))?.map_err(map_error)
    }

    /// The names of the tables, indices and triggers that are in the file.
    fn existing_objects(&self) -> Result<BTreeSet<String>, DbError> {
        let (_, rows, _) = self.query("SELECT name FROM sqlite_master", Vec::new(), None)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row.into_iter().next() {
                Some(Val::Text(name)) => Some(name),
                _ => None,
            })
            .collect())
    }
}

/// A statement with its placeholders numbered, made once when the database opens.
#[derive(Clone, Debug)]
struct Plan {
    /// One entry per SQL text of the statement, or why the statement cannot run.
    steps: Result<Vec<Numbered>, String>,
    /// The parameters that are read with `json_each(:name)`: they take a longer text.
    arrays: BTreeSet<String>,
}

fn plan_of(statement: &Statement) -> Plan {
    let mut steps = Vec::new();
    let mut failure = None;
    for sql in &statement.sql {
        if sqltext::has_positional(sql) {
            // A registry made of parts may still write `?`: the values come in declared order.
            let count = sqltext::positional_count(sql);
            if count != statement.params.len() {
                failure = Some(format!("the SQL has {count} placeholders and the statement declares {} parameters", statement.params.len()));
                break;
            }
            steps.push(Numbered { sql: sql.clone(), names: statement.params.iter().map(|p| p.name.clone()).collect() });
        } else {
            steps.push(sqltext::number_placeholders(sql));
        }
    }
    let arrays = statement.sql.iter().flat_map(|sql| sqltext::json_each_params(sql)).collect();
    Plan { steps: failure.map_or(Ok(steps), Err), arrays }
}

/// What a call of [`LocalDb::prepare_all`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrepareReport {
    /// The statements that were tried (a static list is not).
    pub statements: usize,
    /// The SQL texts that were tried (a transaction has several).
    pub texts: usize,
    /// The texts the engine prepared.
    pub prepared: usize,
    /// `(statement, the engine's sentence)` for every text it refused.
    pub failed: Vec<(String, String)>,
}

/// One column of a table as the engine reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    /// The column name.
    pub name: String,
    /// The declared type (`TEXT`, `INTEGER`, `REAL`).
    pub sql_type: String,
    /// `NOT NULL`.
    pub not_null: bool,
    /// Part of the primary key.
    pub pk: bool,
}

/// The arguments of one call, checked and complete.
struct Bound {
    values: BTreeMap<String, Val>,
    supplied: BTreeSet<String>,
}

/// The database in a file of this device.
pub struct LocalDb {
    registry: Registry,
    plans: BTreeMap<String, Plan>,
    limits: Limits,
    engine: Mutex<Engine>,
}

impl fmt::Debug for LocalDb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalDb")
            .field("tables", &self.registry.tables().count())
            .field("statements", &self.plans.len())
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl LocalDb {
    /// Opens the database file at `path`, or makes it, and creates the tables of `reg`.
    ///
    /// The folder is made when it is not there. A table, an index or a trigger that the file has
    /// already is left alone: a file made by an older version keeps its tables (a change of a table
    /// is a migration, which is not here yet).
    ///
    /// # Errors
    ///
    /// What the engine says: the file is not a database, the disk is full, a table cannot be made.
    pub fn open(path: &Path, reg: Registry) -> Result<LocalDb, DbError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            azul_storage::durable::create_private_dirs(parent)
                .map_err(|e| DbError::Sql(format!("the folder of the database cannot be made: {}", e.kind())))?;
        }
        azul_storage::durable::open_private(
            path,
            std::fs::OpenOptions::new().write(true).create(true).truncate(false),
        )
        .map_err(|e| DbError::Sql(format!("the file of the database cannot be made: {}", e.kind())))?;
        let text = path.to_str().ok_or_else(|| DbError::Sql("the path of the database is not valid text".to_string()))?;
        LocalDb::start(text, reg)
    }

    /// A database in memory, with the tables of `reg`. Nothing is written to a file.
    ///
    /// # Errors
    ///
    /// What the engine says when a table cannot be made.
    pub fn in_memory(reg: Registry) -> Result<LocalDb, DbError> {
        LocalDb::start(":memory:", reg)
    }

    fn start(path: &str, reg: Registry) -> Result<LocalDb, DbError> {
        let engine = Engine::open(path)?;
        let existing = engine.existing_objects()?;
        for object in reg.ddl_objects() {
            if existing.contains(&object.name) {
                continue;
            }
            engine
                .execute(&object.sql, Vec::new())
                .map_err(|e| DbError::Sql(format!("the {} {} cannot be made: {e}", object.kind, object.name)))?;
        }
        engine.execute("PRAGMA foreign_keys = ON", Vec::new())?;
        let plans = reg.statements().map(|s| (s.name.clone(), plan_of(s))).collect();
        Ok(LocalDb { registry: reg, plans, limits: Limits::default(), engine: Mutex::new(engine) })
    }

    /// The limits of this database.
    #[must_use]
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Sets the limits (from a setting). A value outside the range that works is capped, and the
    /// sentences say which ([`limits::clamp_limits`]).
    pub fn set_limits(&mut self, asked: Limits) -> Vec<String> {
        let (limits, notes) = limits::clamp_limits(asked);
        self.limits = limits;
        notes
    }

    /// Prepares the SQL of every statement of the registry without running it, to find the ones the
    /// engine refuses.
    #[must_use]
    pub fn prepare_all(&self) -> PrepareReport {
        let engine = self.lock();
        let mut report = PrepareReport::default();
        for statement in self.registry.statements() {
            if statement.kind == StmtKind::Static {
                continue;
            }
            let Some(plan) = self.plans.get(&statement.name) else { continue };
            report.statements += 1;
            match &plan.steps {
                Err(why) => report.failed.push((statement.name.clone(), why.clone())),
                Ok(steps) => {
                    for step in steps {
                        report.texts += 1;
                        match engine.prepare(&step.sql) {
                            Ok(()) => report.prepared += 1,
                            Err(e) => report.failed.push((statement.name.clone(), e.to_string())),
                        }
                    }
                }
            }
        }
        report
    }

    /// The columns of `table` as the engine reports them (`PRAGMA table_info`), in the order the
    /// table has them. The tests compare it with the registry.
    ///
    /// # Errors
    ///
    /// [`DbError::BadArgument`] for a table the registry does not have, or what the engine says.
    pub fn table_info(&self, table: &str) -> Result<Vec<ColumnInfo>, DbError> {
        if self.registry.table(table).is_none() {
            return Err(LocalDb::bad("table_info", "table", "the registry has no such table".to_string()));
        }
        let engine = self.lock();
        let (_, rows, _) = engine.query(&format!("PRAGMA table_info({table})"), Vec::new(), None)?;
        let mut out = Vec::new();
        for row in rows {
            if let [_, Val::Text(name), Val::Text(sql_type), Val::Int(not_null), _, Val::Int(pk)] = row.as_slice() {
                out.push(ColumnInfo { name: name.clone(), sql_type: sql_type.clone(), not_null: *not_null != 0, pk: *pk > 0 });
            }
        }
        Ok(out)
    }

    /// The names of the tables, indices and triggers the file has.
    ///
    /// # Errors
    ///
    /// What the engine says.
    pub fn object_names(&self) -> Result<BTreeSet<String>, DbError> {
        self.lock().existing_objects()
    }

    fn lock(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bad(statement: &str, param: &str, why: String) -> DbError {
        DbError::BadArgument { statement: statement.to_string(), param: param.to_string(), why }
    }

    /// Checks and completes the arguments.
    fn bind(&self, statement: &Statement, plan: &Plan, args: &[(&str, Val)]) -> Result<Bound, DbError> {
        let limits = &self.limits;
        let name = statement.name.as_str();
        if args.len() > limits.max_params {
            return Err(LocalDb::bad(name, "", limits::too_many_params(args.len(), limits.max_params)));
        }
        let mut values: BTreeMap<String, Val> = BTreeMap::new();
        let mut supplied: BTreeSet<String> = BTreeSet::new();
        for (arg, value) in args {
            let def = statement
                .params
                .iter()
                .find(|p| p.name == *arg)
                .ok_or_else(|| LocalDb::bad(name, arg, "the statement has no such parameter".to_string()))?;
            if !supplied.insert((*arg).to_string()) {
                return Err(LocalDb::bad(name, arg, "the argument is given twice".to_string()));
            }
            let array = plan.arrays.contains(*arg);
            let cap = if array { limits.max_text_bytes.saturating_mul(limits::ARRAY_FACTOR) } else { limits.max_text_bytes };
            let coerced = coerce(def, value, cap, array).map_err(|why| LocalDb::bad(name, arg, why))?;
            values.insert((*arg).to_string(), coerced);
        }
        for def in &statement.params {
            if values.contains_key(&def.name) {
                continue;
            }
            let value = match (&def.default, def.name.as_str()) {
                (Some(default), _) => {
                    let value = Val::from_json(default)
                        .map_err(|why| LocalDb::bad(name, &def.name, format!("the default is not a value: {why}")))?;
                    coerce(def, &value, usize::MAX, false).map_err(|why| LocalDb::bad(name, &def.name, why))?
                }
                (None, "limit") => Val::Int(i64::try_from(limits.max_rows).unwrap_or(i64::MAX)),
                (None, "offset") => Val::Int(0),
                (None, _) if def.optional => Val::Null,
                (None, _) => return Err(LocalDb::bad(name, &def.name, "the argument is missing".to_string())),
            };
            values.insert(def.name.clone(), value);
        }
        if let Some(Val::Int(n)) = values.get("limit") {
            match usize::try_from(*n) {
                Ok(n) if n <= limits.max_rows => {}
                Ok(n) => return Err(LocalDb::bad(name, "limit", limits::page_too_large(n, limits.max_rows))),
                Err(_) => return Err(LocalDb::bad(name, "limit", "a page size is not negative".to_string())),
            }
        }
        Ok(Bound { values, supplied })
    }

    /// The values of one SQL text, in the order of its numbered placeholders.
    fn values_of(statement: &Statement, step: &Numbered, bound: &Bound) -> Result<Vec<Value>, DbError> {
        let mut out = Vec::with_capacity(step.names.len());
        for name in &step.names {
            if let Some(value) = bound.values.get(name) {
                out.push(value_of(value));
            } else if let Some(base) = name.strip_suffix("__set").filter(|base| bound.values.contains_key(*base)) {
                out.push(Value::Integer(i64::from(bound.supplied.contains(base))));
            } else {
                return Err(DbError::Sql(format!("{}: the placeholder :{name} has no value", statement.name)));
            }
        }
        Ok(out)
    }

    /// The SQL with the ORDER BY the caller asked for, from the whitelist of the statement.
    fn sorted(statement: &Statement, sql: &str, bound: &Bound) -> Result<String, DbError> {
        if statement.order_by.is_empty() {
            return Ok(sql.to_string());
        }
        let by = match bound.values.get("sort_by") {
            Some(Val::Text(text)) if !text.is_empty() => text.as_str(),
            _ => return Ok(sql.to_string()),
        };
        let column = statement
            .order_by
            .iter()
            .find(|c| c.as_str() == by)
            .or_else(|| statement.order_by.iter().find(|c| c.rsplit('.').next() == Some(by)))
            .ok_or_else(|| {
                LocalDb::bad(&statement.name, "sort_by", "this list cannot be sorted by that column".to_string())
            })?;
        let direction = match bound.values.get("sort_order") {
            Some(Val::Text(text)) if text.eq_ignore_ascii_case("DESC") => "DESC",
            Some(Val::Text(text)) if text.is_empty() || text.eq_ignore_ascii_case("ASC") => "ASC",
            Some(Val::Null) | None => "ASC",
            Some(_) => return Err(LocalDb::bad(&statement.name, "sort_order", "the order is ASC or DESC".to_string())),
        };
        let Some(order_at) = sqltext::top_level_keyword(sql, "ORDER").last().copied() else {
            return Err(DbError::Sql(format!("{}: the statement has no ORDER BY to replace", statement.name)));
        };
        let end = sqltext::top_level_keyword(sql, "LIMIT").into_iter().find(|p| *p > order_at).unwrap_or(sql.len());
        Ok(format!(
            "{}ORDER BY {column} {direction} {}",
            sql.get(..order_at).unwrap_or_default(),
            sql.get(end..).unwrap_or_default()
        ))
    }

    /// Runs the SQL texts of a statement in order and gives the rows of the last query, or
    /// `changes`.
    fn steps(&self, engine: &Engine, statement: &Statement, steps: &[Numbered], bound: &Bound) -> Result<Rows, DbError> {
        let mut last: Option<Rows> = None;
        let mut changes: i64 = 0;
        for (index, step) in steps.iter().enumerate() {
            let sql = if index == 0 { LocalDb::sorted(statement, &step.sql, bound)? } else { step.sql.clone() };
            let values = LocalDb::values_of(statement, step, bound)?;
            if sqltext::returns_rows(&sql) {
                let (columns, rows, over) = engine.query(&sql, values, Some(self.limits.max_rows))?;
                if over {
                    return Err(DbError::TooManyRows { statement: statement.name.clone(), cap: self.limits.max_rows });
                }
                last = Some(Rows { columns, rows });
            } else {
                let n = engine.execute(&sql, values)?;
                changes = changes.saturating_add(i64::try_from(n).unwrap_or(i64::MAX));
            }
        }
        Ok(last.unwrap_or_else(|| Rows { columns: vec!["changes".to_string()], rows: vec![vec![Val::Int(changes)]] }))
    }

    /// Runs the statement `name`. `in_tx` is true inside [`ErpDb::transaction`]: a statement of the
    /// kind Transaction then joins the transaction that is open.
    fn run_with(
        &self,
        engine: &Engine,
        name: &str,
        args: &[(&str, Val)],
        in_tx: bool,
        touched: Option<&mut Touched>,
    ) -> Result<Rows, DbError> {
        let statement = self.registry.statement(name).ok_or_else(|| DbError::UnknownStatement(name.to_string()))?;
        let plan = self.plans.get(name).ok_or_else(|| DbError::UnknownStatement(name.to_string()))?;
        if statement.kind == StmtKind::Static {
            return Err(LocalDb::bad(name, "", "a static list is built by the app and does not run on the database".to_string()));
        }
        let steps = plan.steps.as_ref().map_err(|why| DbError::Sql(format!("{name}: {why}")))?;
        let bound = self.bind(statement, plan, args)?;
        let own_transaction = statement.kind == StmtKind::Transaction && !in_tx;
        if own_transaction {
            engine.execute("BEGIN", Vec::new())?;
        }
        let result = self.steps(engine, statement, steps, &bound);
        if own_transaction {
            if result.is_ok() {
                if let Err(e) = engine.execute("COMMIT", Vec::new()) {
                    let _ = engine.execute("ROLLBACK", Vec::new());
                    return Err(e);
                }
            } else {
                let _ = engine.execute("ROLLBACK", Vec::new());
            }
        }
        let rows = result?;
        if let Some(touched) = touched {
            touched.0.extend(touched_of(statement, &bound));
        }
        Ok(rows)
    }
}

/// The rows a write touched: the table and the primary key of each, from the arguments.
fn touched_of(statement: &Statement, bound: &Bound) -> Vec<(String, Vec<Val>)> {
    let mut out = Vec::new();
    for target in &statement.writes {
        let array = target.pk_params.iter().find_map(|p| p.split_once("[].").map(|(name, _)| name.to_string()));
        match array {
            None => {
                let pk: Option<Vec<Val>> = target.pk_params.iter().map(|p| bound.values.get(p).cloned()).collect();
                if let Some(pk) = pk.filter(|pk| !pk.contains(&Val::Null)) {
                    out.push((target.table.clone(), pk));
                }
            }
            Some(array) => {
                let Some(Val::Text(text)) = bound.values.get(&array) else { continue };
                let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text) else { continue };
                for item in &items {
                    let pk: Option<Vec<Val>> = target
                        .pk_params
                        .iter()
                        .map(|p| match p.split_once("[].") {
                            Some((_, key)) => item.get(key).and_then(|v| Val::from_json(v).ok()),
                            None => bound.values.get(p).cloned(),
                        })
                        .collect();
                    if let Some(pk) = pk.filter(|pk| !pk.contains(&Val::Null)) {
                        out.push((target.table.clone(), pk));
                    }
                }
            }
        }
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn coerce(def: &ParamDef, value: &Val, text_cap: usize, array: bool) -> Result<Val, String> {
    match (def.ty, value) {
        (_, Val::Null) => {
            if def.optional {
                Ok(Val::Null)
            } else {
                Err("a value is required, NULL is not accepted".to_string())
            }
        }
        (_, Val::Blob(_)) => Err("bytes are not accepted here".to_string()),
        (ColType::Text, Val::Text(text)) => {
            if text.len() > text_cap {
                Err(if array { limits::array_too_long(text.len(), text_cap) } else { limits::text_too_long(text.len(), text_cap) })
            } else {
                Ok(Val::Text(text.clone()))
            }
        }
        (ColType::Text, _) => Err("a text is needed".to_string()),
        (ColType::Integer | ColType::Money, Val::Int(i)) => Ok(Val::Int(*i)),
        (ColType::Integer | ColType::Money, Val::Text(text)) => {
            text.trim().parse::<i64>().map(Val::Int).map_err(|_| "a whole number is needed".to_string())
        }
        (ColType::Integer, Val::Real(r)) => {
            if r.is_finite() && r.fract() == 0.0 && r.abs() < 9.0e15 {
                Ok(Val::Int(*r as i64))
            } else {
                Err("a whole number is needed".to_string())
            }
        }
        (ColType::Money, Val::Real(_)) => Err("an amount is a whole number of minor units (cents), not a fraction".to_string()),
        (ColType::Real, Val::Real(r)) => {
            if r.is_finite() {
                Ok(Val::Real(*r))
            } else {
                Err("a finite number is needed".to_string())
            }
        }
        (ColType::Real, Val::Int(i)) => Ok(Val::Real(*i as f64)),
        (ColType::Real, Val::Text(text)) => match text.trim().parse::<f64>() {
            Ok(r) if r.is_finite() => Ok(Val::Real(r)),
            _ => Err("a number is needed".to_string()),
        },
    }
}

impl ErpDb for LocalDb {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let engine = self.lock();
        self.run_with(&engine, statement, args, false, None)
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        let engine = self.lock();
        engine.execute("BEGIN", Vec::new())?;
        let mut tx = LocalTx { db: self, engine: &engine, touched: Touched::default() };
        let outcome = catch_unwind(AssertUnwindSafe(|| f(&mut tx)));
        match outcome {
            Ok(Ok(())) => {
                if let Err(e) = engine.execute("COMMIT", Vec::new()) {
                    let _ = engine.execute("ROLLBACK", Vec::new());
                    return Err(e);
                }
                Ok(tx.touched)
            }
            Ok(Err(e)) => {
                let _ = engine.execute("ROLLBACK", Vec::new());
                Err(e)
            }
            Err(_) => {
                let _ = engine.execute("ROLLBACK", Vec::new());
                Err(DbError::Sql("the transaction stopped on an internal error and was rolled back".to_string()))
            }
        }
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        let def = self
            .registry
            .table(table)
            .ok_or_else(|| LocalDb::bad("row_image", "table", "the registry has no such table".to_string()))?;
        if pk.len() != def.pk.len() {
            return Err(LocalDb::bad("row_image", "pk", format!("the table has {} key columns and {} values were given", def.pk.len(), pk.len())));
        }
        let args: Vec<(&str, Val)> = def.pk.iter().map(String::as_str).zip(pk.iter().cloned()).collect();
        let rows = self.run(&format!("{table}__get"), &args)?;
        Ok(rows.rows.into_iter().next().map(|row| rows.columns.iter().cloned().zip(row).collect()))
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        let engine = self.lock();
        let (_, rows, _) = engine.query("PRAGMA integrity_check", Vec::new(), Some(1_000))?;
        for row in rows {
            if let Some(Val::Text(message)) = row.first() {
                if message != "ok" {
                    return Err(DbError::Constraint(format!("the integrity check of the engine says: {message}")));
                }
            }
        }
        for (table, column, target, target_column) in self.registry.foreign_keys() {
            let sql = format!(
                "SELECT COUNT(*) FROM {table} AS t WHERE t.{column} IS NOT NULL AND NOT EXISTS (SELECT 1 FROM {target} AS p WHERE p.{target_column} = t.{column})"
            );
            let (_, found, _) = engine.query(&sql, Vec::new(), Some(1))?;
            if let Some(Val::Int(n)) = found.first().and_then(|r| r.first()) {
                if *n > 0 {
                    return Err(DbError::Constraint(format!("{table}.{column} points at {target}.{target_column} in {n} rows that are not there")));
                }
            }
        }
        Ok(())
    }
}

/// A transaction of [`LocalDb`]: the statements share the connection that is locked for it.
struct LocalTx<'a> {
    db: &'a LocalDb,
    engine: &'a Engine,
    touched: Touched,
}

impl Tx for LocalTx<'_> {
    fn run(&mut self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        self.db.run_with(self.engine, statement, args, true, Some(&mut self.touched))
    }
}

#[cfg(test)]
#[path = "local_db_test.rs"]
mod local_db_test;
