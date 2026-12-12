//! The turso spike of lane L1 (design sections 3.2 and 17.3, OI-3 and OI-14): what the engine under
//! `LocalDb` can do, measured on the 178 tables and the 473 statements of the registry's data.
//!
//! These tests talk to turso directly and use no code of the crate: they say whether `turso-azul`
//! 0.7.4 carries the registry, before the registry is written. Every test prints one line that
//! starts with `SPIKE` (run with `-- --nocapture`).

use std::collections::BTreeSet;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use serde_json::Value as Json;
use turso::{params::Params, Builder, Connection, Database, Value};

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

/// A panic of the engine is an error here, so that one failing statement does not hide the others.
fn guard<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| "the engine panicked".to_string())
}

struct Eng {
    conn: Connection,
    _db: Database,
}

impl Eng {
    fn open(path: &str) -> Result<Eng, String> {
        let db = guard(|| block_on(Builder::new_local(path).build()))?.map_err(|e| e.to_string())?;
        let conn = db.connect().map_err(|e| e.to_string())?;
        Ok(Eng { conn, _db: db })
    }

    fn exec(&self, sql: &str) -> Result<u64, String> {
        self.exec_with(sql, Vec::new())
    }

    fn exec_with(&self, sql: &str, params: Vec<Value>) -> Result<u64, String> {
        guard(|| block_on(self.conn.execute(sql, Params::Positional(params))))?.map_err(|e| e.to_string())
    }

    fn rows(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Vec<Value>>, String> {
        guard(|| -> Result<Vec<Vec<Value>>, String> {
            let mut rows = block_on(self.conn.query(sql, Params::Positional(params))).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            while let Some(row) = block_on(rows.next()).map_err(|e| e.to_string())? {
                out.push((0..row.column_count()).map(|i| row.get_value(i).unwrap_or(Value::Null)).collect());
            }
            Ok(out)
        })?
    }

    fn prepare(&self, sql: &str) -> Result<(), String> {
        guard(|| block_on(self.conn.prepare(sql)).map(|_| ()).map_err(|e| e.to_string()))?
    }

    fn count(&self, sql: &str) -> i64 {
        match self.rows(sql, Vec::new()).ok().and_then(|r| r.into_iter().next()).and_then(|r| r.into_iter().next()) {
            Some(Value::Integer(n)) => n,
            _ => -1,
        }
    }
}

fn say(name: &str, verdict: &str) {
    println!("SPIKE {name}: {verdict}");
}

// ---- the schema, read straight from the data file ----

fn schema() -> Json {
    serde_json::from_str(include_str!("../data/schema.json")).expect("schema.json is JSON")
}

fn money() -> BTreeSet<String> {
    let doc: Json = serde_json::from_str(include_str!("../data/money_columns.json")).expect("JSON");
    doc["columns"].as_array().expect("a list").iter().filter_map(|c| c.as_str().map(str::to_string)).collect()
}

struct Table {
    name: String,
    create: String,
    indices: Vec<String>,
    fks: Vec<(String, String, String)>,
    columns: Vec<String>,
}

/// The 178 + 3 tables as DDL, columns sorted by name, tenant_id dropped, money INTEGER, other
/// NUMERIC REAL. `with_fk` adds the FOREIGN KEY clauses.
fn tables(with_fk: bool) -> Vec<Table> {
    let schema = schema();
    let money = money();
    let mut out = Vec::new();
    for module in schema["modules"].as_object().expect("modules").values() {
        let Some(tables) = module.get("tables").and_then(Json::as_object) else { continue };
        for (name, table) in tables {
            let cols = table["columns"].as_object().expect("columns");
            let mut names: Vec<&String> = cols.keys().filter(|c| c.as_str() != "tenant_id").collect();
            names.sort();
            let mut defs = Vec::new();
            let mut pks = Vec::new();
            let mut fks = Vec::new();
            for c in &names {
                let col = &cols[c.as_str()];
                let ty = match col["type"].as_str().unwrap_or("TEXT") {
                    "NUMERIC" | "DECIMAL(15,2)" => {
                        if money.contains(&format!("{name}.{c}")) {
                            "INTEGER"
                        } else {
                            "REAL"
                        }
                    }
                    other => other,
                };
                let mut def = format!("{c} {ty}");
                if col["pk"].as_bool() == Some(true) {
                    pks.push(c.to_string());
                }
                if col["not_null"].as_bool() == Some(true) {
                    def.push_str(" NOT NULL");
                }
                if col["unique"].as_bool() == Some(true) {
                    def.push_str(" UNIQUE");
                }
                match &col["default"] {
                    Json::String(s) => def.push_str(&format!(" DEFAULT {s}")),
                    Json::Number(n) => def.push_str(&format!(" DEFAULT {n}")),
                    _ => {}
                }
                defs.push(def);
                if let Some(fk) = col["fk"].as_str() {
                    let (t, rest) = fk.split_once('(').expect("fk form t(c)");
                    let target_col = rest.trim_end_matches(')');
                    if t != "tenant_settings" || target_col != "tenant_id" {
                        fks.push((c.to_string(), t.to_string(), target_col.to_string()));
                    }
                }
            }
            if !pks.is_empty() {
                defs.push(format!("PRIMARY KEY ({})", pks.join(", ")));
            }
            if with_fk {
                for (c, t, tc) in &fks {
                    defs.push(format!("FOREIGN KEY ({c}) REFERENCES {t}({tc})"));
                }
            }
            let mut indices = Vec::new();
            for index in table["indices"].as_array().cloned().unwrap_or_default() {
                let cols: Vec<String> = match &index {
                    Json::String(s) => vec![s.clone()],
                    Json::Array(a) => a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect(),
                    _ => Vec::new(),
                };
                if cols.iter().any(|c| c == "tenant_id") || cols.is_empty() {
                    continue;
                }
                indices.push(format!("CREATE INDEX IF NOT EXISTS idx_{}_{} ON {} ({})", name, cols.join("_"), name, cols.join(", ")));
            }
            out.push(Table {
                name: name.clone(),
                create: format!("CREATE TABLE IF NOT EXISTS {name} ({})", defs.join(", ")),
                indices,
                fks,
                columns: names.iter().map(|c| c.to_string()).collect(),
            });
        }
    }
    out
}

// ---- the queries ----

/// Every SQL text of the query files: (query name, part, sql).
fn statements() -> Vec<(String, String, String)> {
    const FILES: [&str; 27] = [
        include_str!("../data/queries/accounting.json"),
        include_str!("../data/queries/admin.json"),
        include_str!("../data/queries/ap.json"),
        include_str!("../data/queries/ar.json"),
        include_str!("../data/queries/assets.json"),
        include_str!("../data/queries/auth.json"),
        include_str!("../data/queries/banking.json"),
        include_str!("../data/queries/billing.json"),
        include_str!("../data/queries/common.json"),
        include_str!("../data/queries/comms.json"),
        include_str!("../data/queries/core.json"),
        include_str!("../data/queries/crm.json"),
        include_str!("../data/queries/dashboard.json"),
        include_str!("../data/queries/data.json"),
        include_str!("../data/queries/ecommerce.json"),
        include_str!("../data/queries/hr.json"),
        include_str!("../data/queries/imports.json"),
        include_str!("../data/queries/inventory.json"),
        include_str!("../data/queries/logistics.json"),
        include_str!("../data/queries/manufacturing.json"),
        include_str!("../data/queries/pm.json"),
        include_str!("../data/queries/procurement.json"),
        include_str!("../data/queries/quality.json"),
        include_str!("../data/queries/returns.json"),
        include_str!("../data/queries/sales.json"),
        include_str!("../data/queries/support.json"),
        include_str!("../data/queries/system.json"),
    ];
    let mut out = Vec::new();
    for text in FILES {
        let doc: Json = serde_json::from_str(text).expect("a query file is JSON");
        for list in doc["queries"]["modules"].as_object().expect("modules").values() {
            for query in list.as_array().expect("a list of queries") {
                let mut queries: Vec<&Json> = vec![query];
                if query["name"].as_str() == Some("common") {
                    queries = query
                        .as_object()
                        .expect("an object")
                        .values()
                        .filter_map(Json::as_array)
                        .flatten()
                        .filter(|q| q.get("name").is_some())
                        .collect();
                }
                for q in queries {
                    let name = q["name"].as_str().unwrap_or("?").to_string();
                    match &q["sql"] {
                        Json::String(s) => out.push((name.clone(), "sql".to_string(), s.clone())),
                        Json::Object(o) => {
                            for (k, v) in o {
                                if let Some(s) = v.as_str() {
                                    out.push((name.clone(), format!("sql.{k}"), s.to_string()));
                                }
                            }
                        }
                        _ => {}
                    }
                    for (i, step) in q["steps"].as_array().cloned().unwrap_or_default().iter().enumerate() {
                        if let Some(s) = step["sql"].as_str() {
                            out.push((name.clone(), format!("step{}", i + 1), s.to_string()));
                        }
                    }
                    for part in ["parent", "children"] {
                        if let Some(s) = q[part]["sql"].as_str() {
                            out.push((name.clone(), part.to_string(), s.to_string()));
                        }
                    }
                }
            }
        }
    }
    out
}

fn create_all(eng: &Eng, with_fk: bool) -> (usize, Vec<String>) {
    let mut made = 0;
    let mut failed = Vec::new();
    for t in tables(with_fk) {
        match eng.exec(&t.create) {
            Ok(_) => made += 1,
            Err(e) => failed.push(format!("{}: {e}", t.name)),
        }
    }
    (made, failed)
}

// ---- tests ----

#[test]
fn spike_creates_every_table_in_memory() {
    let eng = Eng::open(":memory:").expect("an in-memory database opens");
    let (made, failed) = create_all(&eng, false);
    say("tables (memory, no fk)", &format!("{made} created, {} failed {:?}", failed.len(), &failed[..failed.len().min(5)]));
    assert_eq!(failed.len(), 0, "{failed:?}");
    assert_eq!(made, tables(false).len());
    assert_eq!(made, 181, "178 tables of the old schema and the 3 of the assets");
}

#[test]
fn spike_creates_every_table_with_foreign_keys_and_indices() {
    let eng = Eng::open(":memory:").expect("an in-memory database opens");
    assert!(eng.exec("PRAGMA foreign_keys = ON").is_ok() || eng.rows("PRAGMA foreign_keys = ON", Vec::new()).is_ok());
    let (made, failed) = create_all(&eng, true);
    say("tables (memory, with fk)", &format!("{made} created, {} failed {:?}", failed.len(), &failed[..failed.len().min(5)]));
    let mut idx_ok = 0;
    let mut idx_failed = Vec::new();
    let mut idx_total = 0;
    for t in tables(true) {
        for sql in &t.indices {
            idx_total += 1;
            match eng.exec(sql) {
                Ok(_) => idx_ok += 1,
                Err(e) => idx_failed.push(format!("{sql}: {e}")),
            }
        }
    }
    say("indices", &format!("{idx_ok} of {idx_total} created {:?}", &idx_failed[..idx_failed.len().min(5)]));
    let fk_total: usize = tables(true).iter().map(|t| t.fks.len()).sum();
    let listed = eng.rows("PRAGMA foreign_key_list(invoice_lines)", Vec::new());
    say("fk declared", &format!("{fk_total}; foreign_key_list(invoice_lines) = {:?}", listed.as_ref().map(Vec::len)));
    let master = eng.count("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index'");
    say("sqlite_master indexes", &master.to_string());
    assert_eq!(failed.len(), 0, "{failed:?}");
    assert_eq!(idx_failed.len(), 0, "{idx_failed:?}");
}

#[test]
fn spike_creates_every_table_in_a_file_and_reopens_it() {
    let path = std::env::temp_dir().join(format!("azerp-spike-{}.db", std::process::id()));
    let name = path.to_str().expect("utf-8 path").to_string();
    {
        let eng = Eng::open(&name).expect("a file database opens");
        let (made, failed) = create_all(&eng, true);
        say("tables (file)", &format!("{made} created, {} failed {:?}", failed.len(), &failed[..failed.len().min(3)]));
        assert_eq!(failed.len(), 0, "{failed:?}");
        eng.exec("INSERT INTO roles (id, name) VALUES ('r1', 'Administrator')").expect("insert");
    }
    let again = Eng::open(&name).expect("the file opens again");
    let n = again.count("SELECT COUNT(*) FROM roles");
    let tables_n = again.count("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'");
    say("reopen", &format!("roles rows {n}, tables {tables_n}"));
    assert_eq!(n, 1);
    assert!(tables_n >= 181);
    for suffix in ["", "-wal", "-shm", "-log"] {
        let _ = std::fs::remove_file(format!("{name}{suffix}"));
    }
}

#[test]
fn spike_two_memory_databases_are_two_databases() {
    let a = Eng::open(":memory:").expect("opens");
    let b = Eng::open(":memory:").expect("opens");
    a.exec("CREATE TABLE only_in_a (x INTEGER)").expect("create");
    let seen_by_b = b.rows("SELECT COUNT(*) FROM only_in_a", Vec::new());
    say("memory isolation", &format!("b sees a's table: {}", seen_by_b.is_ok()));
    assert!(seen_by_b.is_err(), "two `:memory:` databases share their tables");
}

#[test]
fn spike_prepares_the_statements() {
    let eng = Eng::open(":memory:").expect("opens");
    let (made, failed) = create_all(&eng, true);
    assert_eq!((made, failed.len()), (181, 0), "{failed:?}");
    let all = statements();
    let mut prepared = 0;
    let mut failures = Vec::new();
    let mut skipped = 0;
    for (name, part, sql) in &all {
        let text = sql.trim().trim_end_matches(';').trim();
        if text.starts_with("--") || text.contains("...") || text.contains("ARRAY<") || text.is_empty() {
            skipped += 1;
            continue;
        }
        match eng.prepare(text) {
            Ok(()) => prepared += 1,
            Err(e) => failures.push(format!("{name} [{part}]: {e}")),
        }
    }
    say("statements", &format!("{} texts, {prepared} prepared, {} failed, {skipped} not SQL", all.len(), failures.len()));
    for f in &failures {
        println!("SPIKE   failed {f}");
    }
    // The sqlite3 run of the design: 434 prepare of 473, 39 do not (6 are not SQL, 33 are wrong
    // in the data). turso may differ by a few; the fixes are the data's.
    assert!(prepared >= 400, "only {prepared} statements prepare");
}

#[test]
fn spike_foreign_keys_are_enforced() {
    let eng = Eng::open(":memory:").expect("opens");
    let on = eng.rows("PRAGMA foreign_keys = ON", Vec::new());
    let value = eng.rows("PRAGMA foreign_keys", Vec::new());
    say("pragma foreign_keys", &format!("set {:?}, read {:?}", on.is_ok(), value));
    eng.exec("CREATE TABLE parent (id TEXT PRIMARY KEY)").expect("parent");
    eng.exec("CREATE TABLE child (id TEXT PRIMARY KEY, parent_id TEXT, FOREIGN KEY (parent_id) REFERENCES parent(id))")
        .expect("child");
    eng.exec("INSERT INTO parent (id) VALUES ('p1')").expect("parent row");
    let ok = eng.exec("INSERT INTO child (id, parent_id) VALUES ('c1', 'p1')");
    let orphan = eng.exec("INSERT INTO child (id, parent_id) VALUES ('c2', 'nope')");
    let null_fk = eng.exec("INSERT INTO child (id, parent_id) VALUES ('c3', NULL)");
    let delete_parent = eng.exec("DELETE FROM parent WHERE id = 'p1'");
    say(
        "fk enforcement",
        &format!("valid insert {ok:?}; orphan insert {orphan:?}; null fk {null_fk:?}; delete of a used parent {delete_parent:?}"),
    );
    let check = eng.rows("PRAGMA foreign_key_check", Vec::new());
    say("pragma foreign_key_check", &format!("{:?}", check.as_ref().map(Vec::len)));
    assert!(ok.is_ok());
    assert!(null_fk.is_ok());
    assert!(orphan.is_err(), "an orphan row was accepted: foreign keys are not enforced");
    assert!(delete_parent.is_err(), "a parent in use was deleted: foreign keys are not enforced");
}

#[test]
fn spike_transactions_commit_and_roll_back() {
    let eng = Eng::open(":memory:").expect("opens");
    eng.exec("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT NOT NULL)").expect("create");
    eng.exec("BEGIN").expect("begin");
    eng.exec_with("INSERT INTO t (id, v) VALUES (?, ?)", vec![Value::Integer(1), Value::Text("a".into())]).expect("insert");
    eng.exec("ROLLBACK").expect("rollback");
    let after_rollback = eng.count("SELECT COUNT(*) FROM t");
    eng.exec("BEGIN").expect("begin");
    eng.exec_with("INSERT INTO t (id, v) VALUES (?, ?)", vec![Value::Integer(2), Value::Text("b".into())]).expect("insert");
    let violation = eng.exec_with("INSERT INTO t (id, v) VALUES (?, ?)", vec![Value::Integer(3), Value::Null]);
    eng.exec("COMMIT").expect("commit");
    let after_commit = eng.count("SELECT COUNT(*) FROM t");
    eng.exec("SAVEPOINT s1").expect("savepoint");
    eng.exec("INSERT INTO t (id, v) VALUES (4, 'd')").expect("insert");
    let rollback_to = eng.exec("ROLLBACK TO s1");
    eng.exec("RELEASE s1").ok();
    let after_savepoint = eng.count("SELECT COUNT(*) FROM t");
    say(
        "transactions",
        &format!("rows after rollback {after_rollback}, after commit {after_commit} (not-null violation {:?}), rollback to savepoint {rollback_to:?} leaves {after_savepoint}", violation.is_err()),
    );
    assert_eq!(after_rollback, 0);
    assert_eq!(after_commit, 1);
    assert!(violation.is_err());
}

const TRIGGER_TABLES: &str = "
CREATE TABLE journal_entries (id TEXT PRIMARY KEY, status TEXT NOT NULL DEFAULT 'DRAFT', description TEXT, reversal_of TEXT);
CREATE TABLE journal_lines (id TEXT PRIMARY KEY, journal_entry_id TEXT NOT NULL, debit INTEGER NOT NULL DEFAULT 0, credit INTEGER NOT NULL DEFAULT 0);
CREATE TABLE audit_logs (id TEXT PRIMARY KEY, action TEXT NOT NULL);
";

const TRIGGERS: [&str; 7] = [
    "CREATE TRIGGER je_no_delete BEFORE DELETE ON journal_entries WHEN OLD.status IN ('POSTED', 'REVERSED') BEGIN SELECT RAISE(ABORT, 'a posted journal entry cannot be deleted'); END",
    "CREATE TRIGGER je_no_update BEFORE UPDATE ON journal_entries WHEN OLD.status = 'REVERSED' OR (OLD.status = 'POSTED' AND (NEW.status NOT IN ('POSTED', 'REVERSED') OR NEW.id IS NOT OLD.id OR NEW.description IS NOT OLD.description)) BEGIN SELECT RAISE(ABORT, 'a posted journal entry cannot be changed'); END",
    "CREATE TRIGGER jl_no_insert BEFORE INSERT ON journal_lines WHEN (SELECT status FROM journal_entries WHERE id = NEW.journal_entry_id) IN ('POSTED', 'REVERSED') BEGIN SELECT RAISE(ABORT, 'the entry is posted'); END",
    "CREATE TRIGGER jl_no_update BEFORE UPDATE ON journal_lines WHEN (SELECT status FROM journal_entries WHERE id = OLD.journal_entry_id) IN ('POSTED', 'REVERSED') BEGIN SELECT RAISE(ABORT, 'the entry is posted'); END",
    "CREATE TRIGGER jl_no_delete BEFORE DELETE ON journal_lines WHEN (SELECT status FROM journal_entries WHERE id = OLD.journal_entry_id) IN ('POSTED', 'REVERSED') BEGIN SELECT RAISE(ABORT, 'the entry is posted'); END",
    "CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit_logs BEGIN SELECT RAISE(ABORT, 'the audit log is append only'); END",
    "CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit_logs BEGIN SELECT RAISE(ABORT, 'the audit log is append only'); END",
];

#[test]
fn spike_triggers_make_a_posted_entry_immutable() {
    let eng = Eng::open(":memory:").expect("opens");
    for statement in TRIGGER_TABLES.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        eng.exec(statement).expect("table");
    }
    let mut created = 0;
    let mut failed = Vec::new();
    for trigger in TRIGGERS {
        match eng.exec(trigger) {
            Ok(_) => created += 1,
            Err(e) => failed.push(e),
        }
    }
    say("triggers created", &format!("{created} of {}, failed {failed:?}", TRIGGERS.len()));
    assert!(failed.is_empty(), "{failed:?}");
    eng.exec("INSERT INTO journal_entries (id, description) VALUES ('e1', 'draft')").expect("entry");
    eng.exec("INSERT INTO journal_lines (id, journal_entry_id, debit) VALUES ('l1', 'e1', 100)").expect("line on a draft");
    eng.exec("INSERT INTO journal_lines (id, journal_entry_id, credit) VALUES ('l2', 'e1', 100)").expect("line on a draft");
    let edit_draft = eng.exec("UPDATE journal_lines SET debit = 90 WHERE id = 'l1'");
    let edit_draft_back = eng.exec("UPDATE journal_lines SET debit = 100 WHERE id = 'l1'");
    let post = eng.exec("UPDATE journal_entries SET status = 'POSTED' WHERE id = 'e1'");
    let raw_line_update = eng.exec("UPDATE journal_lines SET debit = 1 WHERE id = 'l1'");
    let raw_line_delete = eng.exec("DELETE FROM journal_lines WHERE id = 'l2'");
    let new_line = eng.exec("INSERT INTO journal_lines (id, journal_entry_id, debit) VALUES ('l3', 'e1', 5)");
    let entry_edit = eng.exec("UPDATE journal_entries SET description = 'changed' WHERE id = 'e1'");
    let entry_unpost = eng.exec("UPDATE journal_entries SET status = 'DRAFT' WHERE id = 'e1'");
    let entry_delete = eng.exec("DELETE FROM journal_entries WHERE id = 'e1'");
    let reverse = eng.exec("UPDATE journal_entries SET status = 'REVERSED' WHERE id = 'e1'");
    let after_reverse = eng.exec("UPDATE journal_entries SET status = 'POSTED' WHERE id = 'e1'");
    eng.exec("INSERT INTO audit_logs (id, action) VALUES ('a1', 'POST')").expect("audit insert");
    let audit_update = eng.exec("UPDATE audit_logs SET action = 'x' WHERE id = 'a1'");
    let audit_delete = eng.exec("DELETE FROM audit_logs WHERE id = 'a1'");
    say("trigger draft edit", &format!("{:?} {:?}", edit_draft.is_ok(), edit_draft_back.is_ok()));
    say("trigger post", &format!("{post:?}"));
    say(
        "trigger refusals",
        &format!(
            "line update {:?}; line delete {:?}; new line {:?}; entry edit {:?}; unpost {:?}; entry delete {:?}; reverse allowed {:?}; after reverse {:?}; audit update {:?}; audit delete {:?}",
            raw_line_update.as_ref().err(),
            raw_line_delete.as_ref().err(),
            new_line.as_ref().err(),
            entry_edit.as_ref().err(),
            entry_unpost.as_ref().err(),
            entry_delete.as_ref().err(),
            reverse.is_ok(),
            after_reverse.as_ref().err(),
            audit_update.as_ref().err(),
            audit_delete.as_ref().err(),
        ),
    );
    assert!(edit_draft.is_ok() && edit_draft_back.is_ok() && post.is_ok());
    assert!(raw_line_update.is_err() && raw_line_delete.is_err() && new_line.is_err());
    assert!(entry_edit.is_err() && entry_unpost.is_err() && entry_delete.is_err());
    assert!(reverse.is_ok(), "{reverse:?}");
    assert!(after_reverse.is_err());
    assert!(audit_update.is_err() && audit_delete.is_err());
    let line = eng.rows("SELECT debit FROM journal_lines WHERE id = 'l1'", Vec::new()).expect("rows");
    assert_eq!(line, vec![vec![Value::Integer(100)]], "the refused updates changed nothing");
}

#[test]
fn spike_functions_the_statements_use() {
    let eng = Eng::open(":memory:").expect("opens");
    eng.exec("CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT, n REAL DEFAULT 0, created TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)")
        .expect("create");
    let checks: Vec<(&str, &str)> = vec![
        ("strftime", "SELECT strftime('%Y-%m', '2026-12-12')"),
        ("date()", "SELECT date('2026-12-12', '-30 days')"),
        ("datetime()", "SELECT datetime('2026-12-12 10:00:00', '+1 day')"),
        ("julianday", "SELECT CAST(julianday('2026-12-12') - julianday('2026-12-01') AS INTEGER)"),
        ("CURRENT_DATE", "SELECT CURRENT_DATE"),
        ("json_extract", "SELECT json_extract('{\"a\": {\"b\": 7}}', '$.a.b')"),
        ("json_each", "SELECT value FROM json_each('[\"x\", \"y\"]')"),
        ("json_each insert-select", "SELECT json_extract(value, '$.id') FROM json_each('[{\"id\": \"a\"}, {\"id\": \"b\"}]')"),
        ("group_concat", "SELECT group_concat(name, ',') FROM (SELECT 'a' AS name UNION ALL SELECT 'b')"),
        ("COALESCE", "SELECT COALESCE(NULL, 'x'), IFNULL(NULL, 3)"),
        ("CASE", "SELECT CASE WHEN 1 = 1 THEN 'y' ELSE 'n' END"),
        ("UNION ALL", "SELECT 1 UNION ALL SELECT 2"),
        ("subquery in union", "SELECT * FROM (SELECT 1 AS a UNION ALL SELECT 2) ORDER BY a DESC"),
        ("LIKE concat", "SELECT 'abcdef' LIKE '%' || 'cd' || '%'"),
        ("IS NOT", "SELECT 1 IS NOT NULL, NULL IS NOT 1"),
        ("window row_number", "SELECT row_number() OVER (ORDER BY a) FROM (SELECT 1 AS a)"),
        ("numbered parameter", "SELECT ?1 + ?1"),
        ("LIMIT parameter", "SELECT 1 LIMIT ?1 OFFSET ?2"),
        ("integer division and round", "SELECT round(10 / 3.0, 2), 7 / 2"),
        ("substr lower upper", "SELECT substr('abcdef', 2, 3), lower('AB'), upper('ab')"),
    ];
    for (name, sql) in checks {
        let params: Vec<Value> = if sql.contains("?2") {
            vec![Value::Integer(5), Value::Integer(0)]
        } else if sql.contains("?1") {
            vec![Value::Integer(4)]
        } else {
            Vec::new()
        };
        let got = eng.rows(sql, params);
        say(&format!("fn {name}"), &format!("{got:?}"));
    }
    let upsert = eng.exec("INSERT INTO kv (key, value) VALUES ('a', '1') ON CONFLICT(key) DO UPDATE SET value = excluded.value");
    let upsert2 = eng.exec("INSERT INTO kv (key, value) VALUES ('a', '2') ON CONFLICT(key) DO UPDATE SET value = excluded.value, created = CURRENT_TIMESTAMP");
    let got = eng.rows("SELECT value, n, typeof(n), length(created) FROM kv", Vec::new());
    say("upsert", &format!("{upsert:?} {upsert2:?} -> {got:?}"));
    assert!(upsert.is_ok() && upsert2.is_ok());
    let batch = eng.exec_with(
        "INSERT INTO kv (key, value) SELECT json_extract(value, '$.k'), json_extract(value, '$.v') FROM json_each(?1)",
        vec![Value::Text("[{\"k\": \"b\", \"v\": \"2\"}, {\"k\": \"c\", \"v\": \"3\"}]".into())],
    );
    say("batch insert from json_each", &format!("{batch:?} rows {}", eng.count("SELECT COUNT(*) FROM kv")));
    assert_eq!(eng.count("SELECT COUNT(*) FROM kv"), 3, "{batch:?}");
    let in_list = eng.rows("SELECT key FROM kv WHERE key IN (SELECT value FROM json_each(?1)) ORDER BY key", vec![Value::Text("[\"a\", \"c\"]".into())]);
    say("IN over json_each", &format!("{in_list:?}"));
    assert_eq!(in_list.map(|r| r.len()), Ok(2));
}

#[test]
fn spike_value_types() {
    let eng = Eng::open(":memory:").expect("opens");
    eng.exec("CREATE TABLE v (id TEXT PRIMARY KEY, money INTEGER NOT NULL DEFAULT 0, qty REAL NOT NULL DEFAULT 0, note TEXT, flag INTEGER)")
        .expect("create");
    eng.exec("INSERT INTO v (id, money, qty) VALUES ('a', 119000, 19)").expect("insert");
    eng.exec_with(
        "INSERT INTO v (id, money, qty, note, flag) VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![Value::Text("b".into()), Value::Integer(5), Value::Real(0.5), Value::Null, Value::Integer(1)],
    )
    .expect("insert");
    let got = eng.rows("SELECT id, money, qty, note, flag, typeof(qty) FROM v ORDER BY id", Vec::new()).expect("rows");
    say("value types", &format!("{got:?}"));
    assert_eq!(got[0][2], Value::Real(19.0), "a REAL column gives a real back");
    assert_eq!(got[0][1], Value::Integer(119_000));
    let info = eng.rows("PRAGMA table_info(v)", Vec::new()).expect("table_info");
    say("table_info", &format!("{info:?}"));
    assert_eq!(info.len(), 5);
    let integrity = eng.rows("PRAGMA integrity_check", Vec::new());
    say("integrity_check", &format!("{integrity:?}"));
    assert!(integrity.is_ok());
    let big = eng.exec_with("INSERT INTO v (id, money) VALUES (?1, ?2)", vec![Value::Text("c".into()), Value::Integer(i64::MAX)]);
    say("i64::MAX", &format!("{big:?}"));
    assert!(big.is_ok());
}

#[test]
fn spike_table_info_of_the_registry_tables_matches_the_ddl() {
    let eng = Eng::open(":memory:").expect("opens");
    let (made, failed) = create_all(&eng, true);
    assert_eq!((made, failed.len()), (181, 0), "{failed:?}");
    let mut wrong = Vec::new();
    for t in tables(true) {
        let info = eng.rows(&format!("PRAGMA table_info({})", t.name), Vec::new()).expect("table_info");
        let names: Vec<String> = info
            .iter()
            .filter_map(|r| match r.get(1) {
                Some(Value::Text(n)) => Some(n.clone()),
                _ => None,
            })
            .collect();
        if names != t.columns {
            wrong.push(t.name.clone());
        }
    }
    say("table_info columns", &format!("{} tables differ from the DDL order {:?}", wrong.len(), &wrong[..wrong.len().min(5)]));
    assert!(wrong.is_empty(), "{wrong:?}");
}
