//! The DDL of the shipped registry runs on the engine, and the engine reports what the registry says.
//!
//! One suite runs on both databases: [`MemDb`] and [`LocalDb`] in a file. A database file is made in
//! the temp folder of the machine the tests run on; the file name has the process id.

use std::path::PathBuf;

use azul_erp_core::{ColType, DbError, ErpDb, LocalDb, MemDb, Registry, Val};

fn registry() -> Registry {
    Registry::embedded().expect("the shipped data loads")
}

fn file_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("azerp-ddl-{}-{name}.db", std::process::id()))
}

/// Runs `f` on a thread of `bytes` of stack. The engine parses a trigger and a long statement
/// recursively: a debug build needs more than the 2 MiB of a test thread, a release build needs less
/// than 1 MiB (the test at the end of this file).
fn on_stack<T: Send + 'static>(bytes: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    match std::thread::Builder::new().stack_size(bytes).spawn(f) {
        Ok(handle) => handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(e) => panic!("a thread of {bytes} bytes of stack was not made: {e}"),
    }
}

/// The stack of a test: plenty, so that a debug build runs.
fn big<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    on_stack(64 << 20, f)
}

fn sql_type(ty: ColType) -> &'static str {
    match ty {
        ColType::Text => "TEXT",
        ColType::Integer | ColType::Money => "INTEGER",
        ColType::Real => "REAL",
    }
}

/// The number of statements of the shipped registry that are not static lists, and the number of SQL
/// texts they have (a transaction has several). Every one of them must prepare.
const STATEMENTS: usize = 1910;
const TEXTS: usize = 1926;

macro_rules! suite {
    ($name:ident, $make:expr) => {
        mod $name {
            use super::*;

            fn open(test: &str) -> impl ErpDb + Tables {
                let make: fn(Registry, &str) -> _ = $make;
                make(registry(), test)
            }

            #[test]
            fn every_table_exists_and_equals_the_registry() {
                let db = open("columns");
                let reg = registry();
                let mut count = 0;
                for table in reg.tables() {
                    let info = db.columns(&table.name).unwrap_or_else(|e| panic!("{}: {e}", table.name));
                    let want: Vec<(String, String, bool, bool)> = table
                        .columns
                        .iter()
                        .map(|c| (c.name.clone(), sql_type(c.ty).to_string(), c.not_null, table.pk.contains(&c.name)))
                        .collect();
                    let got: Vec<(String, String, bool, bool)> =
                        info.iter().map(|c| (c.name.clone(), c.sql_type.to_uppercase(), c.not_null, c.pk)).collect();
                    assert_eq!(got.len(), want.len(), "the number of columns of {}", table.name);
                    for (g, w) in got.iter().zip(&want) {
                        assert_eq!(g.0, w.0, "column order of {}", table.name);
                        assert_eq!(g.1, w.1, "type of {}.{}", table.name, g.0);
                        assert_eq!(g.3, w.3, "key of {}.{}", table.name, g.0);
                        if !w.3 {
                            assert_eq!(g.2, w.2, "not null of {}.{}", table.name, g.0);
                        }
                    }
                    count += 1;
                }
                assert_eq!(count, 181);
            }

            #[test]
            fn every_index_and_every_trigger_exists() {
                let db = open("objects");
                let reg = registry();
                let names = db.names().expect("the names");
                let mut counts = (0, 0, 0);
                for object in reg.ddl_objects() {
                    assert!(names.contains(&object.name), "the {} {} is missing", object.kind, object.name);
                    match object.kind {
                        "table" => counts.0 += 1,
                        "index" => counts.1 += 1,
                        _ => counts.2 += 1,
                    }
                }
                assert_eq!(counts, (181, 285, 7));
                for trigger in [
                    "azerp_journal_entries_locked_update",
                    "azerp_journal_entries_locked_delete",
                    "azerp_journal_lines_locked_insert",
                    "azerp_journal_lines_locked_update",
                    "azerp_journal_lines_locked_delete",
                    "azerp_audit_logs_append_only_update",
                    "azerp_audit_logs_append_only_delete",
                ] {
                    assert!(names.contains(trigger), "{trigger}");
                }
            }

            #[test]
            fn every_statement_prepares() {
                big(|| {
                let db = open("prepare");
                let reg = registry();
                let report = db.prepare();
                assert!(report.failed.is_empty(), "the engine refused: {:#?}", report.failed);
                let expected = reg.statements().filter(|s| s.kind != azul_erp_core::StmtKind::Static).count();
                assert_eq!(report.statements, expected);
                assert_eq!(report.prepared, report.texts);
                println!("REGISTRY statements prepared {} of {} ({} texts)", report.statements, expected, report.texts);
                assert_eq!((report.statements, report.texts), (STATEMENTS, TEXTS));
                });
            }

            #[test]
            fn an_empty_database_passes_its_integrity_check() {
                let db = open("integrity");
                db.integrity_check().expect("an empty database is whole");
            }

            #[test]
            fn only_a_registered_statement_runs() {
                let db = open("unknown");
                assert_eq!(db.run("DROP TABLE users", &[]), Err(DbError::UnknownStatement("DROP TABLE users".to_string())));
                assert!(matches!(db.run("users__nonsense", &[]), Err(DbError::UnknownStatement(_))));
            }

            #[test]
            fn a_foreign_key_is_enforced() {
                let db = open("fk");
                let result = db.run("users__insert", &[
                    ("id", Val::from("u-1")),
                    ("email", Val::from("a@example.com")),
                    ("full_name", Val::from("Ada")),
                    ("password_hash", Val::from("x")),
                    ("role_id", Val::from("no-such-role")),
                ]);
                assert!(matches!(result, Err(DbError::Constraint(_))), "{result:?}");
            }
        }
    };
}

/// What the suite needs of a database besides [`ErpDb`], the same on both.
trait Tables {
    fn columns(&self, table: &str) -> Result<Vec<azul_erp_core::local_db::ColumnInfo>, DbError>;
    fn names(&self) -> Result<std::collections::BTreeSet<String>, DbError>;
    fn prepare(&self) -> azul_erp_core::local_db::PrepareReport;
}

impl Tables for MemDb {
    fn columns(&self, table: &str) -> Result<Vec<azul_erp_core::local_db::ColumnInfo>, DbError> {
        self.table_info(table)
    }
    fn names(&self) -> Result<std::collections::BTreeSet<String>, DbError> {
        self.object_names()
    }
    fn prepare(&self) -> azul_erp_core::local_db::PrepareReport {
        self.prepare_all()
    }
}

impl Tables for LocalDb {
    fn columns(&self, table: &str) -> Result<Vec<azul_erp_core::local_db::ColumnInfo>, DbError> {
        self.table_info(table)
    }
    fn names(&self) -> Result<std::collections::BTreeSet<String>, DbError> {
        self.object_names()
    }
    fn prepare(&self) -> azul_erp_core::local_db::PrepareReport {
        self.prepare_all()
    }
}

suite!(in_memory, |reg, _test| MemDb::new(reg).expect("opens in memory"));
suite!(in_a_file, |reg, test| {
    let path = file_path(test);
    LocalDb::open(&path, reg).expect("opens the file")
});

#[test]
fn a_database_file_opened_again_keeps_its_rows_and_creates_nothing_twice() {
    let path = file_path("again");
    {
        let db = LocalDb::open(&path, registry()).expect("opens");
        db.run("roles__insert", &[("id", Val::from("r-1")), ("name", Val::from("Clerk"))]).expect("inserts");
    }
    let db = LocalDb::open(&path, registry()).expect("opens again, with every table there already");
    let rows = db.run("roles__get", &[("id", Val::from("r-1"))]).expect("reads");
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.get(0, "name"), Some(&Val::from("Clerk")));
    let names = db.object_names().expect("names");
    assert_eq!(names.len(), registry().ddl_objects().len() + names.iter().filter(|n| n.starts_with("sqlite_")).count());
    db.integrity_check().expect("whole");
}

#[test]
fn two_memory_databases_are_two_databases() {
    let a = MemDb::new(registry()).expect("opens");
    let b = MemDb::new(registry()).expect("opens");
    a.run("roles__insert", &[("id", Val::from("r-1")), ("name", Val::from("Clerk"))]).expect("inserts");
    assert_eq!(a.run("roles__count", &[]).expect("counts").get(0, "total"), Some(&Val::Int(1)));
    assert_eq!(b.run("roles__count", &[]).expect("counts").get(0, "total"), Some(&Val::Int(0)));
}

#[test]
fn money_is_stored_as_whole_minor_units_and_a_fraction_is_refused() {
    let db = MemDb::new(registry()).expect("opens");
    let reg = registry();
    let account = |id: &str, opening: Val| {
        db.run(
            "chart_of_accounts__insert",
            &[
                ("id", Val::from(id)),
                ("account_number", Val::from(id)),
                ("name", Val::from("Cash")),
                ("type", Val::from("ASSET")),
                ("opening_balance", opening),
            ],
        )
    };
    assert_eq!(reg.table("chart_of_accounts").and_then(|t| t.columns.iter().find(|c| c.name == "opening_balance")).map(|c| c.ty), Some(ColType::Money));
    account("1000", Val::Int(123_456)).expect("whole cents are accepted");
    let row = db.run("chart_of_accounts__get", &[("id", Val::from("1000"))]).expect("reads");
    assert_eq!(row.get(0, "opening_balance"), Some(&Val::Int(123_456)));
    match account("1001", Val::Real(12.5)) {
        Err(DbError::BadArgument { param, why, .. }) => {
            assert_eq!(param, "opening_balance");
            assert!(why.contains("whole number"), "{why}");
        }
        other => panic!("a fraction of a cent was expected to be refused, got {other:?}"),
    }
    // Text that is a whole number is read as one (a field of a form).
    account("1002", Val::from(" 4200 ")).expect("a text of digits is a number");
    let row = db.run("chart_of_accounts__get", &[("id", Val::from("1002"))]).expect("reads");
    assert_eq!(row.get(0, "opening_balance"), Some(&Val::Int(4200)));
}
