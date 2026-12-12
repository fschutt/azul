//! The rule tests on the database: the fixtures go into a `MemDb` through `load_tables` and come
//! back through `dump_tables`, and the rules that the database itself keeps (posted entries are
//! immutable, the period lock is stored) are tried through the registered statements.
//!
//! Every test here is ignored until lane L1 has built `Registry::load`, `MemDb`, `load_tables` and
//! `dump_tables` (on master they are shells that answer "not built"). When L1 lands, main removes
//! the `#[ignore]` lines and runs this file; `database()` is the one place that may need the final
//! name of L1's data loader. The same invariants run on the files in `rules_fixtures.rs`.
//!
//! lane L5: owns this file.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use azul_erp_core::registry::DataSet;
use azul_erp_core::scene::TableMap;
use azul_erp_core::{dump_tables, load_tables, ErpDb, MemDb, Registry, Val};
use common::{fixture, invariants, rows, text, with_overlay};
use serde_json::Value;

/// Runs `f` on a thread with a big stack. The engine parses the triggers and long statements
/// recursively: a debug build needs more than the 2 MiB of a test thread.
fn big<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    match std::thread::Builder::new().stack_size(64 << 20).spawn(f) {
        Ok(handle) => handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(e) => panic!("a thread with a big stack was not made: {e}"),
    }
}

fn collect(root: &Path, folder: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "json") {
            let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if let Ok(content) = std::fs::read_to_string(&path) {
                out.push((name, content));
            }
        }
    }
}

/// The packed data of the crate: every JSON file under `data/`, named by its path below `data/`
/// (`schema.json`, `queries/accounting.json`). Use L1's own constructor here once it exists.
fn data_set() -> DataSet {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    DataSet::new(files)
}

fn database() -> MemDb {
    let _ = data_set;
    let registry = Registry::embedded().unwrap_or_else(|e| panic!("the registry did not load: {e}"));
    MemDb::new(registry).unwrap_or_else(|e| panic!("the database was not made: {e}"))
}

fn loaded(names: &[&str]) -> MemDb {
    let db = database();
    for name in names {
        load_tables(&db, &fixture(name)).unwrap_or_else(|e| panic!("{name}.json did not load: {e}"));
    }
    db
}

/// The rows of every table that has rows, as sorted JSON texts, so that two maps compare without
/// the order of the rows (the dump orders by primary key, the files too, but an overlay is appended)
/// and without the empty tables a dump may list.
fn canonical(tables: &TableMap) -> BTreeMap<String, Vec<String>> {
    tables
        .iter()
        .filter(|(_, table_rows)| !table_rows.is_empty())
        .map(|(table, table_rows)| {
            let mut texts: Vec<String> = table_rows.iter().map(|r| Value::Object(r.clone()).to_string()).collect();
            texts.sort();
            (table.clone(), texts)
        })
        .collect()
}

#[test]
fn the_empty_company_loads_and_dumps_as_it_went() {
    big(|| {
        let db = loaded(&["empty_company"]);
        let dump = dump_tables(&db).expect("the dump");
        assert_eq!(canonical(&dump), canonical(&fixture("empty_company")), "dump_tables(load_tables(file)) is the file");
    });
}

#[test]
fn the_company_loads_and_dumps_as_it_went() {
    big(|| {
        let db = loaded(&["mustermann"]);
        let dump = dump_tables(&db).expect("the dump");
        assert_eq!(canonical(&dump), canonical(&fixture("mustermann")), "dump_tables(load_tables(file)) is the file");
    });
}

#[test]
fn the_overlays_load_on_top_of_the_company() {
    big(|| {
        let company = fixture("mustermann");
        for name in ["scenario_bad_drafts", "scenario_valid_drafts"] {
            let db = loaded(&["mustermann", name]);
            let dump = dump_tables(&db).expect("the dump");
            assert_eq!(canonical(&dump), canonical(&with_overlay(&company, &fixture(name))), "{name}.json on top of mustermann.json");
        }
    });
}

/// 10.1 `gl_posted_entries_balance`, `gl_trial_balance_is_zero` and `inv_stock_equals_movements`
/// on what the database holds, not on the file.
#[test]
fn the_global_invariants_hold_on_the_dump() {
    big(|| {
        let db = loaded(&["mustermann"]);
        let dump = dump_tables(&db).expect("the dump");
        assert_eq!(invariants(&dump), Vec::<String>::new());
        db.integrity_check().expect("the engine's check and the foreign key check");
    });
}

/// 10.1 `gl_closed_year_refuses_posting`, the stored half: the lock of a fiscal year is a row of
/// the database, and it comes back as it went in. Refusing a posting is lane L3a's.
#[test]
fn the_period_lock_is_stored() {
    big(|| {
        let db = loaded(&["mustermann"]);
        let mut status = Vec::new();
        for year in ["fy-2025", "fy-2026"] {
            let image = db.row_image("fiscal_years", &[Val::Text(year.to_string())]).expect("a row image").expect("the fiscal year is there");
            let value = image.iter().find(|(column, _)| column == "status").map(|(_, v)| v.clone());
            status.push(value);
        }
        assert_eq!(status, [Some(Val::Text("CLOSED".to_string())), Some(Val::Text("OPEN".to_string()))]);
    });
}

/// 10.1 `gl_posted_entry_raw_update_aborts`, through the registered statement that reaches the
/// lines: the database refuses to delete the lines of a POSTED entry (a trigger), and lets the
/// lines of a DRAFT go. The statement is `accounting_delete_journal_lines_by_entry_id` of
/// `data/queries/accounting.json`; if the registry names it otherwise, change the constant. When
/// the spike says that triggers are not supported, L1 says so and this test says why it is skipped.
#[test]
fn gl_posted_entry_raw_update_aborts() {
    big(|| {
        const DELETE_LINES: &str = "accounting_delete_journal_lines_by_entry_id";
        let db = loaded(&["mustermann", "scenario_valid_drafts"]);
        let lines_of = |entry: &str| -> usize {
            let dump = dump_tables(&db).expect("the dump");
            rows(&dump, "journal_lines").iter().filter(|l| text(l, "journal_entry_id") == Some(entry)).count()
        };
        let posted = "je-buy-a-0001";
        let before = lines_of(posted);
        assert!(before > 0, "the posted entry has lines");
        let refused = db.run(DELETE_LINES, &[("journal_entry_id", Val::Text(posted.to_string()))]);
        assert!(refused.is_err(), "the lines of a POSTED entry were deleted");
        assert_eq!(lines_of(posted), before, "a refused delete leaves the lines");

        let draft = "je-draft-valid-1";
        assert!(lines_of(draft) > 0, "the draft has lines");
        db.run(DELETE_LINES, &[("journal_entry_id", Val::Text(draft.to_string()))]).expect("the lines of a DRAFT can go");
        assert_eq!(lines_of(draft), 0);
        assert_eq!(invariants(&dump_tables(&db).expect("the dump")), Vec::<String>::new());
    });
}
