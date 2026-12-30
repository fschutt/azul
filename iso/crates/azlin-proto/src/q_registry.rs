//! The statement registry's harness (ARCH31-5, ARCH29 9.10.2 B1.4): every registered statement - a typed
//! [`Select`](crate::q::Select) or a raw write - is prepared by SQLite in memory, with no provider, against
//! the current `control.sql` and against every older schema the registry keeps, so that a statement on
//! a column or a table the DDL lacks fails CI and not a node (X-AR3-N6's structural answer: the node
//! that reads "no such table" as "no rows" is the old way; the registry says which statements need which
//! version, and the one reader that checks `schema_meta.version` at its start is RF14 step 5).
//!
//! azlin-proto has no SQLite (the Workers share the crate and build for wasm32), so the harness is
//! written against [`Sql`], and a crate that tests with `rusqlite` implements it in its tests (azctl's
//! `ctl/q_kit_tests.rs` is the first). A crate registers its statements as a `&[Entry]` and asks
//! [`check_current`] in one test. The harness is compiled in with the feature `pins`, as the other tests'
//! kit is, so that the crates that own statements can call it from their own tests; it is never in a
//! build that ships.
//!
//! What [`check`] holds each entry to:
//!
//! - it prepares on every schema from its `from_version` on, and is refused on every one before it (the
//!   report says what each schema version lacks);
//! - the schemas the registry keeps run from [`OLDEST`] to [`crate::hrana::SCHEMA_VERSION`] without a gap
//!   ([`schemas_are_complete`]: bumping the version without keeping the schema it leaves behind fails);
//! - a select's `filter` orders and limits nothing, names no `rowid`, and every column it names is one
//!   `decide_on` declares ([`crate::q::filter_problem`]; the identifiers are read against the database's
//!   own column list, in one place);
//! - every column a select names is a column of its table;
//! - the words of a `Kind::Word` are plain (`a-z`, `0-9`, `_`): they are written into the statement;
//! - the WORK of a decision statement is bounded by its row bound and not by its table (ARCH31R-8:
//!   `EXPLAIN QUERY PLAN` passes OFFSITE6-4's statement, the same index at 2,000 and at 20,000 rows in
//!   front of the matches, and the work is 13,424 and 85,424 VM steps): [`check_work`] runs a select on a
//!   fixture of N rows and of 8N rows and counts the VM steps; the ratio is the bound.

use std::collections::BTreeSet;

use crate::authority;
use crate::hrana::{self, Value};
use crate::q::{self, Col, Db, Entry, Kind, What};
use crate::schema;

/// The schemas the registry keeps, oldest first, each with its version (`schema_meta.version`): a
/// fixture for every version before the current one (`iso/schema/fixtures/control-v2.sql`, the schema
/// before 6583142ed, which azctl's migration tests read too: one copy), and the live schema (`schema::all()`: the five files
/// in one script, since version 5 the schema of one database that holds the whole set) as the current one. A schema change that raises [`hrana::SCHEMA_VERSION`] adds the schema it leaves
/// behind here, in the same commit.
pub const SCHEMAS: &[(u32, &str)] = &[
    (2, include_str!("../../../schema/fixtures/control-v2.sql")),
    (3, include_str!("../../../schema/fixtures/control-v3.sql")),
    (4, include_str!("../../../schema/fixtures/control-v4.sql")),
    (5, include_str!("../../../schema/fixtures/control-v5.sql")),
    (6, include_str!("../../../schema/fixtures/control-v6.sql")),
    (7, include_str!("../../../schema/fixtures/control-v7.sql")),
    (8, include_str!("../../../schema/fixtures/control-v8.sql")),
    (9, include_str!("../../../schema/fixtures/control-v9.sql")),
    (10, include_str!("../../../schema/fixtures/control-v10.sql")),
    (11, include_str!("../../../schema/fixtures/control-v11.sql")),
    (12, crate::schema::all()),
];

/// The oldest schema version the registry keeps.
pub const OLDEST: u32 = 2;

/// A SQLite the registry prepares statements on: a crate with `rusqlite` implements it in its tests.
pub trait Sql: Sized {
    /// A database in memory with `schema` applied.
    ///
    /// # Errors
    /// SQLite's words when the schema does not apply.
    fn open(schema: &str) -> Result<Self, String>;

    /// Whether the database prepares `sql` (it does not run it).
    ///
    /// # Errors
    /// SQLite's words: `no such column: d.paid_until`.
    fn prepare(&self, sql: &str) -> Result<(), String>;

    /// The names of the columns of `table`.
    ///
    /// # Errors
    /// The table is not in the schema.
    fn columns(&self, table: &str) -> Result<Vec<String>, String>;

    /// The VM steps SQLite takes to run `sql` with `args` to its end: the work, which the plan does not say.
    ///
    /// # Errors
    /// SQLite's words.
    fn steps(&self, sql: &str, args: &[Value]) -> Result<u64, String>;
}

/// Which statements each schema version cannot prepare: what a node of a release that reads them
/// needs the database to have been migrated to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// `(version, the names of the registered statements that version refuses)`, oldest first.
    pub lacks: Vec<(u32, Vec<&'static str>)>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (v, names) in &self.lacks {
            if names.is_empty() {
                writeln!(f, "schema {v}: every registered statement prepares")?;
            } else {
                writeln!(
                    f,
                    "schema {v}: {} need a later one: {}",
                    names.len(),
                    names.join(", ")
                )?;
            }
        }
        Ok(())
    }
}

/// The identifiers of a `where` clause outside its string literals: `a.b` gives `a` and `b`.
#[must_use]
pub fn identifiers(filter: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in filter.chars() {
        if quoted {
            if c == '\'' {
                quoted = false;
            }
            continue;
        }
        if c == '\'' {
            quoted = true;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out.retain(|w| !w.starts_with(|c: char| c.is_ascii_digit()));
    out
}

/// What is wrong with the select `s` of the statement `name` against `db` (the current schema): the
/// problems, each a sentence.
fn select_problems<S: Sql>(db: &S, name: &str, s: &q::Select) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(why) = q::filter_problem(s.filter) {
        problems.push(format!(
            "{name}: the filter {:?} is no clean where clause: {why}",
            s.filter
        ));
    }
    let table: BTreeSet<String> = match db.columns(s.from) {
        Ok(t) => t.into_iter().collect(),
        Err(e) => {
            problems.push(format!("{name}: {e}"));
            return problems;
        }
    };
    let named = |c: &Col| c.name == "rowid" || table.contains(c.name);
    let all: Vec<&Col> = s
        .cols
        .iter()
        .chain(s.decide_on)
        .chain(s.order.iter().map(|(c, _)| c))
        .collect();
    for c in &all {
        if !named(c) {
            problems.push(format!(
                "{name}: {}.{} is no column of the table",
                c.table, c.name
            ));
        }
        if let Kind::Word(words) = c.kind {
            for w in words {
                if w.is_empty()
                    || !w
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                {
                    problems.push(format!("{name}: the word {w:?} of {} is not plain", c.name));
                }
            }
        }
    }
    for id in identifiers(s.filter) {
        if table.contains(&id) && !s.decide_on.iter().any(|c| c.name == id) {
            problems.push(format!(
                "{name}: the filter names the column {id}, which decide_on does not declare (its writer is not judged)"
            ));
        }
    }
    problems
}

/// Whether `kept` (the versions of the schemas a registry keeps, oldest first) is every version from
/// [`OLDEST`] to `newest` (the code's [`hrana::SCHEMA_VERSION`]), with no gap.
///
/// # Errors
/// A sentence naming the versions kept and the one the code expects.
pub fn schemas_complete(kept: &[u32], newest: i64) -> Result<(), String> {
    let have: Vec<i64> = kept.iter().map(|v| i64::from(*v)).collect();
    let want: Vec<i64> = (i64::from(OLDEST)..=newest).collect();
    if have == want {
        Ok(())
    } else {
        Err(format!(
            "the registry keeps the schemas of versions {have:?} and the code expects {newest}: keep every version from {OLDEST} on (the schema a bump leaves behind is a fixture)"
        ))
    }
}

/// [`schemas_complete`] of [`SCHEMAS`] against [`hrana::SCHEMA_VERSION`].
///
/// # Errors
/// As [`schemas_complete`].
pub fn schemas_are_complete() -> Result<(), String> {
    let kept: Vec<u32> = SCHEMAS.iter().map(|(v, _)| *v).collect();
    schemas_complete(&kept, hrana::SCHEMA_VERSION)
}

/// How many times more VM steps a select may take on a table eight times as big: an index seek and a
/// bounded page grow with the log of the table (about 1), a walk past rows that fail a filter grows with
/// the table (8). The ratio is the bound.
pub const WORK_GROWTH_MAX: u64 = 3;

/// A select with the fixture that tells its work: `fill(db, rows)` puts `rows` rows in the tables the
/// select reads (the rows it answers and the rows it has to walk past) and answers the arguments the
/// statement takes.
pub struct Work<S: Sql> {
    pub name: &'static str,
    pub select: &'static q::Checked,
    pub fill: fn(&S, usize) -> Vec<Value>,
}

/// The VM steps of the select of `w` on the newest schema with a fixture of `rows` rows, and with `8 * rows`.
///
/// # Errors
/// SQLite's words, or a schema that does not apply.
pub fn work<S: Sql>(w: &Work<S>, rows: usize) -> Result<(u64, u64), String> {
    let (_, schema) = SCHEMAS.last().ok_or("no schema is kept")?;
    let steps = |n: usize| -> Result<u64, String> {
        let db = S::open(schema)?;
        let args = (w.fill)(&db, n);
        db.steps(&w.select.sql(), &args)
    };
    Ok((steps(rows)?, steps(rows.saturating_mul(8))?))
}

/// Holds the select of `w` to its row bound: on a fixture eight times as big it takes at most
/// [`WORK_GROWTH_MAX`] times the VM steps.
///
/// # Errors
/// The sentence that names the statement and the two step counts, or SQLite's words.
pub fn check_work<S: Sql>(w: &Work<S>, rows: usize) -> Result<(), String> {
    let (small, big) = work(w, rows)?;
    if big <= small.saturating_mul(WORK_GROWTH_MAX) {
        Ok(())
    } else {
        Err(format!(
            "{}: {small} VM steps on {rows} rows and {big} on {}: its work grows with the table, not with its row bound",
            w.name,
            rows.saturating_mul(8)
        ))
    }
}

/// Prepares every entry against every schema of `schemas` (oldest first) and holds the entries to the
/// rules in the module's text; the report lists what each version lacks. The selects are judged against
/// the newest schema.
///
/// # Errors
/// Every problem found, each a sentence naming the statement.
pub fn check<S: Sql>(schemas: &[(u32, &str)], entries: &[Entry]) -> Result<Report, Vec<String>> {
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for e in entries {
        if !seen.insert(e.name) {
            problems.push(format!("{} is registered twice", e.name));
        }
    }
    let newest = schemas.last().map(|(v, _)| *v);
    let mut lacks = Vec::new();
    for (v, schema) in schemas {
        let db = match S::open(schema) {
            Ok(db) => db,
            Err(e) => {
                problems.push(format!("schema {v} does not apply: {e}"));
                continue;
            }
        };
        let mut refused = Vec::new();
        for e in entries {
            match (db.prepare(&e.sql()), *v >= e.from_version) {
                (Ok(()), true) => {}
                (Err(_), false) => refused.push(e.name),
                (Err(why), true) => problems.push(format!(
                    "{} (from schema {}) is refused on schema {v}: {why}",
                    e.name, e.from_version
                )),
                (Ok(()), false) => problems.push(format!(
                    "{} says it needs schema {} and prepares on schema {v}: lower its from_version",
                    e.name, e.from_version
                )),
            }
        }
        lacks.push((*v, refused));
        if Some(*v) == newest {
            for e in entries {
                if let What::Select(s) = e.what {
                    problems.extend(select_problems(&db, e.name, s));
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(Report { lacks })
    } else {
        Err(problems)
    }
}

/// Every entry against the schemas of the DATABASES (ARCH29 9.12.3, version 5): a statement prepares on the schema of the database its tables
/// live in ([`schema::sql`], `common.sql` and its own file) and is refused on each of the others ("no such table"), so a statement that
/// reads a table of one database through the handle of another fails here and not in production; a statement that names the tables of two
/// databases is a finding of its own (one statement, one database). A statement that names no table of the matrix (`Every` tables only, or a
/// node's own SQLite tables) names no database and is not judged. The databases are those with a schema file ([`schema::BUILT`]);
/// the node-written tables, which have no database of their own before 4b and 4c, live in `ctl`'s file.
///
/// # Errors
/// Every problem found, each a sentence naming the statement.
pub fn check_databases<S: Sql>(entries: &[Entry]) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    let mut open: Vec<(Db, S)> = Vec::new();
    for db in schema::BUILT {
        let Some(sql) = schema::sql(db) else { continue };
        match S::open(sql) {
            Ok(s) => open.push((db, s)),
            Err(e) => problems.push(format!("the schema of {} does not apply: {e}", db.name())),
        }
    }
    for e in entries {
        if i64::from(e.from_version) > hrana::SCHEMA_VERSION {
            continue;
        }
        let sql = e.sql();
        match authority::databases_of(&sql).as_slice() {
            [] => {}
            [home] => {
                for (db, s) in &open {
                    match (s.prepare(&sql), db == home) {
                        (Ok(()), true) | (Err(_), false) => {}
                        (Err(why), true) => problems.push(format!(
                            "{} is refused on {}, the database its tables live in: {why}",
                            e.name,
                            db.name()
                        )),
                        (Ok(()), false) => problems.push(format!(
                            "{} prepares on {} as well as on {}: it names a table that is in both schemas, which no table is",
                            e.name,
                            db.name(),
                            home.name()
                        )),
                    }
                }
            }
            homes => problems.push(format!(
                "{} names the tables of {} databases ({}): one statement, one database (ARCH29 9.12.3)",
                e.name,
                homes.len(),
                homes.iter().map(|d| d.name()).collect::<Vec<_>>().join(", ")
            )),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// [`check`] against the schemas the registry keeps ([`SCHEMAS`]), which must be complete, and [`check_databases`] (the same entries against
/// the schema of each database) once those pass.
///
/// # Errors
/// As [`check`], and [`schemas_are_complete`]'s, and [`check_databases`]'s.
pub fn check_current<S: Sql>(entries: &[Entry]) -> Result<Report, Vec<String>> {
    let mut problems: Vec<String> = schemas_are_complete().err().into_iter().collect();
    match check::<S>(SCHEMAS, entries) {
        Ok(report) => {
            if let Err(mut more) = check_databases::<S>(entries) {
                problems.append(&mut more);
            }
            if problems.is_empty() {
                Ok(report)
            } else {
                Err(problems)
            }
        }
        Err(mut more) => {
            problems.append(&mut more);
            Err(problems)
        }
    }
}

#[cfg(test)]
#[path = "tests/q_registry_tests.rs"]
mod tests;
