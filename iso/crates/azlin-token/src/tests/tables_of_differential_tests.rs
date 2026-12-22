//! `hrana::tables_of` against SQLite itself (ARCH29 9.12.5, 4PD-13): for every static statement of the production code that prepares on the schema
//! files, the tables the function names are the tables SQLite's `EXPLAIN` opens (read through `sqlite_master`'s root pages). The guard of a
//! `Handle`, the registry, the source gates and the outbox's splitter all trust `tables_of`; this is the evidence that it reads what the engine
//! reads, over the real statements of the code and not over the cases its author thought of.
//!
//! Two differences are explained and nothing else is: the engine's `sqlite_sequence` (a table with `autoincrement` opens it) is no table of the control
//! plane, and a trigger's body opens tables the statement does not name (the database's own). A statement that does not prepare on the schema (a node's
//! own SQLite tables, a `{}` of composed SQL) is not compared and is counted.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::hrana::tables_of;
use azlin_proto::pins::gate::{self, Root};
use azlin_proto::pins::source;
use rusqlite::Connection;

const ROOTS: [Root; 4] = [
    Root {
        dir: "iso/crates",
        min_files: 300,
    },
    Root {
        dir: "iso/azworker/token/src",
        min_files: 1,
    },
    Root {
        dir: "iso/azworker/watcher/src",
        min_files: 1,
    },
    Root {
        dir: "apps/azctl/src",
        min_files: 40,
    },
];

/// The static statements of the production code: string literals that start with a verb of DML, with no placeholder of composed SQL.
fn statements() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for f in gate::files(&ROOTS) {
        let toks = source::lex(&f.text);
        for item in source::items(&toks) {
            for s in item.strings() {
                let head = s.trim_start();
                let dml = [
                    "select ", "insert ", "update ", "delete ", "replace ", "with ",
                ]
                .iter()
                .any(|v| head.starts_with(v));
                if dml && !s.contains('{') && !s.contains("%s") {
                    out.push((f.rel.clone(), s.to_string()));
                }
            }
        }
    }
    out
}

/// The tables `sql` opens on `conn`, by the root pages of its `OpenRead`, `OpenWrite` and `Clear` instructions: `Err` when it does not prepare.
fn opened(
    conn: &Connection,
    pages: &BTreeMap<i64, String>,
    sql: &str,
) -> Result<BTreeSet<String>, String> {
    let mut stmt = conn
        .prepare(&format!("explain {sql}"))
        .map_err(|e| e.to_string())?;
    let nulls = vec![rusqlite::types::Null; stmt.parameter_count()];
    let mut rows = stmt
        .query(rusqlite::params_from_iter(nulls))
        .map_err(|e| e.to_string())?;
    let mut out = BTreeSet::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let op: String = row.get(1).map_err(|e| e.to_string())?;
        let (p1, p2, p3): (i64, i64, i64) = (
            row.get(2).map_err(|e| e.to_string())?,
            row.get(3).map_err(|e| e.to_string())?,
            row.get(4).map_err(|e| e.to_string())?,
        );
        let root = match op.as_str() {
            "OpenRead" | "OpenWrite" | "ReopenIdx" if p3 == 0 => p2,
            "Clear" => p1,
            _ => continue,
        };
        if let Some(t) = pages.get(&root) {
            out.insert(t.clone());
        }
    }
    Ok(out)
}

/// The schema files in one database, the root page of every table and index named for its table, and the tables each trigger's body touches
/// besides its own.
fn schema() -> (
    Connection,
    BTreeMap<i64, String>,
    BTreeSet<String>,
    BTreeMap<String, BTreeSet<String>>,
) {
    let conn = Connection::open_in_memory().expect("an in-memory database");
    conn.execute_batch(azlin_proto::schema::all())
        .expect("the schema files");
    conn.execute_batch("pragma foreign_keys = off")
        .expect("pragma");
    let mut pages = BTreeMap::new();
    let mut tables = BTreeSet::new();
    let mut triggers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare("select type, name, tbl_name, rootpage, sql from sqlite_master")
            .expect("sqlite_master");
        let mut rows = stmt.query([]).expect("rows");
        while let Some(row) = rows.next().expect("a row") {
            let (kind, name, tbl): (String, String, String) = (
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                row.get(2).unwrap(),
            );
            match kind.as_str() {
                "table" => {
                    tables.insert(name);
                    pages.insert(row.get::<_, i64>(3).unwrap(), tbl);
                }
                "index" => {
                    pages.insert(row.get::<_, i64>(3).unwrap(), tbl);
                }
                "trigger" => {
                    let sql: String = row.get(4).unwrap();
                    let touched: BTreeSet<String> =
                        tables_of(&sql).into_iter().filter(|t| *t != tbl).collect();
                    triggers.entry(tbl).or_default().extend(touched);
                }
                _ => {}
            }
        }
    }
    (conn, pages, tables, triggers)
}

/// The tables a statement over `named` opens through the triggers of those tables (and the triggers of those, until none is new).
fn through_triggers(
    named: &BTreeSet<String>,
    triggers: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut all = named.clone();
    loop {
        let before = all.len();
        for t in all.clone() {
            if let Some(more) = triggers.get(&t) {
                all.extend(more.iter().cloned());
            }
        }
        if all.len() == before {
            return all;
        }
    }
}

/// `tables_of` and the engine name the same tables for every static statement of the code that prepares on the schema (the engine's
/// `sqlite_sequence` and the tables a trigger's body touches are the two explained differences).
#[test]
fn arch31_4p_tables_of_names_the_tables_sqlite_opens() {
    let (conn, pages, tables, triggers) = schema();
    let (mut equal, mut other, mut different) = (0, 0, Vec::new());
    let all = statements();
    for (rel, sql) in &all {
        let Ok(mut engine) = opened(&conn, &pages, sql) else {
            // a node's own SQLite table, or a statement of another dialect: not the control plane's
            other += 1;
            continue;
        };
        engine.remove("sqlite_sequence");
        let named: BTreeSet<String> = tables_of(sql)
            .into_iter()
            .filter(|t| tables.contains(t))
            .collect();
        let allowed = through_triggers(&named, &triggers);
        if named == engine || (named.is_subset(&engine) && engine.is_subset(&allowed)) {
            equal += 1;
        } else {
            different.push(format!(
                "{rel}: tables_of says {named:?}, SQLite opens {engine:?}: {}",
                sql.split_whitespace().collect::<Vec<_>>().join(" ")
            ));
        }
    }
    assert!(
        all.len() > 600,
        "the gate reads the statements of the code: {}",
        all.len()
    );
    assert!(equal > 500, "the engine and tables_of are compared on the real statements: {equal} equal, {other} not the control plane's");
    assert!(
        different.is_empty(),
        "tables_of reads a statement differently from SQLite ({equal} equal):\n{}",
        different.join("\n")
    );
}
