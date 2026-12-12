//! A posted journal entry cannot be changed, and the audit log is append only: the second wall of
//! design section 8.1, at the level of the database (the first wall is the posting function in Rust).
//!
//! Every test runs on the shipped registry in memory, through registered statements only.

use azul_erp_core::{DbError, ErpDb, MemDb, Registry, Val};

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

fn db() -> MemDb {
    MemDb::new(Registry::embedded().expect("the shipped data loads")).expect("opens in memory")
}

fn run(db: &MemDb, statement: &str, args: &[(&str, Val)]) {
    if let Err(e) = db.run(statement, args) {
        panic!("{statement} failed: {e}");
    }
}

fn text(value: &str) -> Val {
    Val::from(value)
}

/// A user, a fiscal year, two accounts and a draft entry of two lines (100.00 debit, 100.00 credit).
fn books(db: &MemDb) {
    run(db, "roles__insert", &[("id", text("r-1")), ("name", text("Accountant"))]);
    run(
        db,
        "users__insert",
        &[
            ("id", text("u-1")),
            ("email", text("a@example.com")),
            ("full_name", text("Ada Accountant")),
            ("password_hash", text("not-a-hash")),
            ("role_id", text("r-1")),
        ],
    );
    run(
        db,
        "fiscal_years__insert",
        &[("id", text("fy-2026")), ("year", Val::Int(2026)), ("start_date", text("2026-01-01")), ("end_date", text("2026-12-31"))],
    );
    for (id, name, kind) in [("1000", "Cash", "ASSET"), ("8400", "Revenue", "REVENUE")] {
        run(
            db,
            "chart_of_accounts__insert",
            &[("id", text(id)), ("account_number", text(id)), ("name", text(name)), ("type", text(kind))],
        );
    }
    run(
        db,
        "journal_entries__insert",
        &[
            ("id", text("je-1")),
            ("entry_date", text("2026-03-01")),
            ("posting_date", text("2026-03-01")),
            ("period", text("2026-03")),
            ("fiscal_year_id", text("fy-2026")),
            ("description", text("Sale")),
            ("created_by_user_id", text("u-1")),
        ],
    );
    line(db, "jl-1", 1, "1000", 10_000, 0);
    line(db, "jl-2", 2, "8400", 0, 10_000);
}

fn line(db: &MemDb, id: &str, number: i64, account: &str, debit: i64, credit: i64) {
    run(
        db,
        "journal_lines__insert",
        &[
            ("id", text(id)),
            ("journal_entry_id", text("je-1")),
            ("line_number", Val::Int(number)),
            ("account_id", text(account)),
            ("debit", Val::Int(debit)),
            ("credit", Val::Int(credit)),
            ("amount_base_currency", Val::Int(debit - credit)),
        ],
    );
}

fn set_status(db: &MemDb, status: &str) -> Result<(), DbError> {
    db.run("journal_entries__update", &[("id", text("je-1")), ("status", text(status))]).map(|_| ())
}

fn refused(result: Result<impl std::fmt::Debug, DbError>, what: &str) -> String {
    match result {
        Err(DbError::Constraint(sentence)) => sentence,
        other => panic!("{what}: the database was expected to refuse, got {other:?}"),
    }
}

#[test]
fn a_draft_entry_and_its_lines_can_be_changed_and_deleted() {
    big(|| {
    let db = db();
    books(&db);
    run(&db, "journal_entries__update", &[("id", text("je-1")), ("description", text("Sale, corrected"))]);
    run(&db, "journal_lines__update", &[("id", text("jl-1")), ("description", text("Cash in"))]);
    run(&db, "journal_lines__delete", &[("id", text("jl-2"))]);
    line(&db, "jl-3", 2, "8400", 0, 10_000);
    let rows = db.run("journal_lines__all", &[]).expect("reads");
    assert_eq!(rows.rows.len(), 2);
    db.integrity_check().expect("whole");
    });
}
#[test]
fn posting_is_allowed_and_a_posted_entry_cannot_be_changed() {
    big(|| {
    let db = db();
    books(&db);
    run(&db, "journal_entries__update", &[("id", text("je-1")), ("status", text("POSTED")), ("posted_by_user_id", text("u-1"))]);

    let sentence = refused(db.run("journal_entries__update", &[("id", text("je-1")), ("description", text("Other"))]), "entry edit");
    assert!(sentence.contains("posted"), "{sentence}");
    refused(db.run("journal_entries__update", &[("id", text("je-1")), ("posting_date", text("2026-04-01"))]), "posting date");
    refused(db.run("journal_entries__delete", &[("id", text("je-1"))]), "entry delete");
    refused(set_status(&db, "DRAFT").map(|()| 0), "unposting");
    refused(set_status(&db, "NONSENSE").map(|()| 0), "a status that is no status");

    let rows = db.run("journal_entries__get", &[("id", text("je-1"))]).expect("reads");
    assert_eq!(rows.get(0, "status"), Some(&text("POSTED")));
    assert_eq!(rows.get(0, "description"), Some(&text("Sale")));
    });
}
#[test]
fn the_lines_of_a_posted_entry_cannot_be_changed_added_or_deleted() {
    big(|| {
    let db = db();
    books(&db);
    set_status(&db, "POSTED").expect("posts");

    let sentence = refused(db.run("journal_lines__update", &[("id", text("jl-1")), ("description", text("Other"))]), "line edit");
    assert!(sentence.contains("posted"), "{sentence}");
    refused(db.run("journal_lines__update", &[("id", text("jl-1")), ("debit", Val::Int(1))]), "line amount");
    refused(db.run("journal_lines__delete", &[("id", text("jl-1"))]), "line delete");
    refused(
        db.run(
            "journal_lines__insert",
            &[
                ("id", text("jl-9")),
                ("journal_entry_id", text("je-1")),
                ("line_number", Val::Int(3)),
                ("account_id", text("1000")),
                ("debit", Val::Int(5)),
                ("amount_base_currency", Val::Int(5)),
            ],
        ),
        "a line added",
    );
    let rows = db.run("journal_lines__all", &[]).expect("reads");
    assert_eq!(rows.rows.len(), 2, "the two lines are as they were");
    assert_eq!(rows.get(0, "debit"), Some(&Val::Int(10_000)));
    });
}
#[test]
fn a_posted_entry_can_be_reversed_and_a_reversed_entry_is_final() {
    big(|| {
    let db = db();
    books(&db);
    set_status(&db, "POSTED").expect("posts");
    set_status(&db, "REVERSED").expect("a posted entry is reversed by a status change");
    refused(set_status(&db, "POSTED").map(|()| 0), "back to posted");
    refused(set_status(&db, "DRAFT").map(|()| 0), "back to draft");
    refused(db.run("journal_entries__update", &[("id", text("je-1")), ("description", text("Other"))]), "edit");
    refused(db.run("journal_entries__delete", &[("id", text("je-1"))]), "delete");
    refused(db.run("journal_lines__delete", &[("id", text("jl-2"))]), "line delete");
    });
}
#[test]
fn a_posting_that_fails_halfway_leaves_the_entry_a_draft() {
    big(|| {
    let db = db();
    books(&db);
    let result = db.transaction(&mut |tx| {
        tx.run("journal_entries__update", &[("id", text("je-1")), ("status", text("POSTED"))])?;
        tx.run("journal_lines__update", &[("id", text("jl-1")), ("description", text("too late"))]).map(|_| ())
    });
    assert!(matches!(result, Err(DbError::Constraint(_))), "{result:?}");
    let rows = db.run("journal_entries__get", &[("id", text("je-1"))]).expect("reads");
    assert_eq!(rows.get(0, "status"), Some(&text("DRAFT")), "the transaction rolled back");
    let touched = db
        .transaction(&mut |tx| {
            tx.run("journal_entries__update", &[("id", text("je-1")), ("status", text("POSTED"))]).map(|_| ())
        })
        .expect("posts on its own");
    assert!(touched.0.iter().any(|(table, key)| table == "journal_entries" && key == &vec![text("je-1")]), "{touched:?}");
    });
}
#[test]
fn the_audit_log_is_append_only() {
    big(|| {
    let db = db();
    run(&db, "audit_logs__insert", &[("id", text("a-1")), ("action", text("LOGIN"))]);
    run(&db, "audit_logs__insert", &[("id", text("a-2")), ("action", text("EXPORT")), ("table_name", text("invoices"))]);
    let sentence = refused(db.run("audit_logs__update", &[("id", text("a-1")), ("action", text("LOGOUT"))]), "log edit");
    assert!(sentence.contains("append only"), "{sentence}");
    refused(db.run("audit_logs__delete", &[("id", text("a-1"))]), "log delete");
    let rows = db.run("audit_logs__all", &[]).expect("reads");
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(rows.get(0, "action"), Some(&text("LOGIN")));
    });
}
#[test]
fn the_audit_statement_of_the_query_files_appends() {
    big(|| {
    let db = db();
    run(&db, "roles__insert", &[("id", text("r-1")), ("name", text("Clerk"))]);
    run(
        &db,
        "users__insert",
        &[
            ("id", text("u-1")),
            ("email", text("a@example.com")),
            ("full_name", text("Ada")),
            ("password_hash", text("x")),
            ("role_id", text("r-1")),
        ],
    );
    run(&db, "system_log_audit_event", &[("id", text("a-1")), ("user_id", text("u-1")), ("action", text("LOGIN"))]);
    let rows = db.run("audit_logs__count", &[]).expect("counts");
    assert_eq!(rows.get(0, "total"), Some(&Val::Int(1)));
    });
}

/// A release build parses the same statements on 1 MiB, the smallest stack a thread of a phone has.
#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_needs_less_than_a_mebibyte_of_stack() {
    on_stack(1 << 20, || {
        let db = db();
        let report = db.prepare_all();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        books(&db);
        set_status(&db, "POSTED").expect("posts");
        refused(db.run("journal_lines__delete", &[("id", text("jl-1"))]), "line delete");
    });
}
