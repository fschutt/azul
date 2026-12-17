use super::*;

use crate::registry::{ColumnDef, SyncClass, TableDef};

fn column(name: &str, ty: ColType, not_null: bool, default: Option<&str>) -> ColumnDef {
    ColumnDef { name: name.to_string(), ty, not_null, unique: false, default: default.map(str::to_string), fk: None, desc: None }
}

fn people() -> TableDef {
    TableDef {
        name: "people".to_string(),
        module: "test".to_string(),
        columns: vec![
            column("age", ColType::Integer, false, None),
            column("email", ColType::Text, false, None),
            column("id", ColType::Text, true, None),
            column("is_active", ColType::Integer, true, Some("1")),
            column("name", ColType::Text, true, None),
            column("rate", ColType::Real, false, None),
            column("salary", ColType::Money, false, None),
        ],
        pk: vec!["id".to_string()],
        indices: vec![vec!["name".to_string()]],
        sync: SyncClass::Rows,
        audited: false,
    }
}

fn pets() -> TableDef {
    let mut owner = column("owner_id", ColType::Text, false, None);
    owner.fk = Some(("people".to_string(), "id".to_string()));
    TableDef {
        name: "pets".to_string(),
        module: "test".to_string(),
        columns: vec![column("id", ColType::Text, true, None), column("name", ColType::Text, false, None), owner],
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    }
}

fn db() -> LocalDb {
    LocalDb::in_memory(Registry::from_parts(vec![people(), pets()], Vec::new())).expect("opens")
}

fn person(db: &LocalDb, id: &str, name: &str) {
    db.run("people__insert", &[("id", Val::from(id)), ("name", Val::from(name))]).expect("inserts");
}

fn bad(result: Result<Rows, DbError>) -> (String, String) {
    match result {
        Err(DbError::BadArgument { param, why, .. }) => (param, why),
        other => panic!("a bad argument was expected, got {other:?}"),
    }
}

fn file_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("azerp-{}-{name}.db", std::process::id()))
}

#[test]
fn the_local_database_is_a_database_and_can_be_shared() {
    fn is_a_database<T: ErpDb>() {}
    fn can_be_shared<T: Send + Sync>() {}
    is_a_database::<LocalDb>();
    can_be_shared::<LocalDb>();
}

#[test]
fn a_database_file_keeps_its_rows_when_it_is_opened_again() {
    let path = file_path("keeps");
    let registry = Registry::from_parts(vec![people(), pets()], Vec::new());
    {
        let db = LocalDb::open(&path, registry.clone()).expect("opens");
        person(&db, "p-1", "Ada");
    }
    let db = LocalDb::open(&path, registry).expect("opens again, the tables are there already");
    let rows = db.run("people__all", &[]).expect("reads");
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.get(0, "name"), Some(&Val::from("Ada")));
    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
}

#[test]
fn an_insert_takes_the_default_of_a_column_left_out() {
    let db = db();
    person(&db, "p-1", "Ada");
    let rows = db.run("people__get", &[("id", Val::from("p-1"))]).expect("reads");
    assert_eq!(rows.get(0, "is_active"), Some(&Val::Int(1)));
    assert_eq!(rows.get(0, "email"), Some(&Val::Null));
}

#[test]
fn a_write_returns_the_number_of_rows_it_changed() {
    let db = db();
    person(&db, "p-1", "Ada");
    let rows = db.run("people__delete", &[("id", Val::from("p-1"))]).expect("deletes");
    assert_eq!(rows.columns, ["changes"]);
    assert_eq!(rows.get(0, "changes"), Some(&Val::Int(1)));
}

#[test]
fn an_update_changes_what_is_given_and_a_null_clears_a_column() {
    let db = db();
    db.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::from("Ada")), ("email", Val::from("a@x.org"))]).expect("inserts");
    db.run("people__update", &[("id", Val::from("p-1")), ("age", Val::Int(36))]).expect("updates");
    let rows = db.run("people__get", &[("id", Val::from("p-1"))]).expect("reads");
    assert_eq!((rows.get(0, "age"), rows.get(0, "email")), (Some(&Val::Int(36)), Some(&Val::from("a@x.org"))), "email is untouched");
    db.run("people__update", &[("id", Val::from("p-1")), ("email", Val::Null)]).expect("updates");
    let rows = db.run("people__get", &[("id", Val::from("p-1"))]).expect("reads");
    assert_eq!((rows.get(0, "age"), rows.get(0, "email")), (Some(&Val::Int(36)), Some(&Val::Null)), "NULL was given, so it is cleared");
}

#[test]
fn the_filters_of_a_list_filter_only_when_they_are_given() {
    let db = db();
    person(&db, "p-1", "Ada Lovelace");
    person(&db, "p-2", "Grace Hopper");
    person(&db, "p-3", "Alan Turing");
    assert_eq!(db.run("people__list", &[]).expect("reads").rows.len(), 3);
    assert_eq!(db.run("people__list", &[("q", Val::from("ra"))]).expect("reads").rows.len(), 1, "Grace");
    assert_eq!(db.run("people__list", &[("q", Val::from("CE"))]).expect("reads").rows.len(), 2, "Lovelace and Grace, in any case");
    assert_eq!(db.run("people__list", &[("name", Val::from("Alan Turing"))]).expect("reads").rows.len(), 1);
    assert_eq!(db.run("people__list", &[("limit", Val::Int(2))]).expect("reads").rows.len(), 2);
    assert_eq!(db.run("people__list", &[("limit", Val::Int(2)), ("offset", Val::Int(2))]).expect("reads").rows.len(), 1);
    let count = db.run("people__count", &[("q", Val::from("ce"))]).expect("counts");
    assert_eq!(count.get(0, "total"), Some(&Val::Int(2)));
}

#[test]
fn a_list_sorts_only_by_a_column_of_its_whitelist() {
    let db = db();
    person(&db, "p-1", "Bea");
    person(&db, "p-2", "Ann");
    person(&db, "p-3", "Cid");
    let by = |column: &str, order: &str| {
        let rows = db.run("people__list", &[("sort_by", Val::from(column)), ("sort_order", Val::from(order))]).expect("reads");
        rows.rows.iter().filter_map(|r| r.get(4).cloned()).collect::<Vec<_>>()
    };
    assert_eq!(by("name", "ASC"), [Val::from("Ann"), Val::from("Bea"), Val::from("Cid")]);
    assert_eq!(by("name", "desc"), [Val::from("Cid"), Val::from("Bea"), Val::from("Ann")]);
    let (param, why) = bad(db.run("people__list", &[("sort_by", Val::from("name; DROP TABLE people"))]));
    assert_eq!(param, "sort_by");
    assert!(why.contains("cannot be sorted"), "{why}");
    let (param, _) = bad(db.run("people__list", &[("sort_by", Val::from("name")), ("sort_order", Val::from("sideways"))]));
    assert_eq!(param, "sort_order");
}

#[test]
fn a_bad_argument_is_named_with_a_sentence() {
    let db = db();
    assert_eq!(bad(db.run("people__get", &[])).0, "id");
    assert!(bad(db.run("people__get", &[])).1.contains("missing"));
    assert_eq!(bad(db.run("people__get", &[("id", Val::from("a")), ("nope", Val::Int(1))])).0, "nope");
    assert!(bad(db.run("people__get", &[("id", Val::from("a")), ("id", Val::from("b"))])).1.contains("twice"));
    assert_eq!(bad(db.run("people__get", &[("id", Val::Int(5))])).0, "id");
    assert_eq!(bad(db.run("people__get", &[("id", Val::Null)])).0, "id");
    assert_eq!(bad(db.run("people__insert", &[("id", Val::from("p")), ("name", Val::from("n")), ("age", Val::from("old"))])).0, "age");
}

#[test]
fn a_text_is_taken_for_a_number_when_it_reads_as_one() {
    let db = db();
    db.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::from("Ada")), ("age", Val::from("36")), ("salary", Val::from(" 120000 ")), ("rate", Val::Int(2))])
        .expect("inserts");
    let rows = db.run("people__get", &[("id", Val::from("p-1"))]).expect("reads");
    assert_eq!(rows.get(0, "age"), Some(&Val::Int(36)));
    assert_eq!(rows.get(0, "salary"), Some(&Val::Int(120_000)));
    assert_eq!(rows.get(0, "rate"), Some(&Val::Real(2.0)));
}

#[test]
fn an_amount_is_a_whole_number_of_minor_units() {
    let db = db();
    let result = db.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::from("Ada")), ("salary", Val::Real(19.99))]);
    let (param, why) = bad(result);
    assert_eq!(param, "salary");
    assert!(why.contains("minor units"), "{why}");
}

#[test]
fn a_foreign_key_is_enforced() {
    let db = db();
    let orphan = db.run("pets__insert", &[("id", Val::from("x-1")), ("owner_id", Val::from("nobody"))]);
    assert!(matches!(orphan, Err(DbError::Constraint(_))), "{orphan:?}");
    person(&db, "p-1", "Ada");
    db.run("pets__insert", &[("id", Val::from("x-1")), ("owner_id", Val::from("p-1"))]).expect("a pet of a person");
    let used = db.run("people__delete", &[("id", Val::from("p-1"))]);
    assert!(matches!(used, Err(DbError::Constraint(_))), "a parent that is used cannot go: {used:?}");
    db.run("pets__insert", &[("id", Val::from("x-2"))]).expect("a pet of nobody has a NULL key");
}

#[test]
fn a_duplicate_key_is_a_constraint_without_a_value() {
    let db = db();
    person(&db, "p-secret-id", "Ada");
    let error = db.run("people__insert", &[("id", Val::from("p-secret-id")), ("name", Val::from("Again"))]).err().expect("refused");
    match error {
        DbError::Constraint(message) => assert!(!message.contains("p-secret-id"), "the message holds a value: {message}"),
        other => panic!("a constraint was expected: {other:?}"),
    }
}

#[test]
fn too_many_arguments_are_capped_with_a_sentence() {
    let db = db();
    let names: Vec<String> = (0..70).map(|i| format!("p{i}")).collect();
    let args: Vec<(&str, Val)> = names.iter().map(|n| (n.as_str(), Val::Int(1))).collect();
    let (_, why) = bad(db.run("people__list", &args));
    assert!(why.contains("70 arguments") && why.contains("64"), "{why}");
}

#[test]
fn a_text_over_the_cap_is_refused_with_its_length() {
    let db = db();
    let long = "x".repeat(limits::MAX_TEXT_BYTES + 1);
    let (param, why) = bad(db.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::Text(long))]));
    assert_eq!(param, "name");
    assert!(why.contains("65537 bytes") && why.contains("65536"), "{why}");
    let fits = "y".repeat(limits::MAX_TEXT_BYTES);
    db.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::Text(fits))]).expect("the cap itself fits");
}

#[test]
fn a_page_over_the_row_cap_is_refused_and_a_read_over_the_cap_says_so() {
    let mut db = db();
    let notes = db.set_limits(Limits { max_rows: 100, ..Limits::default() });
    assert!(notes.is_empty(), "{notes:?}");
    let (param, why) = bad(db.run("people__list", &[("limit", Val::Int(101))]));
    assert_eq!(param, "limit");
    assert!(why.contains("101") && why.contains("100"), "{why}");
    assert_eq!(bad(db.run("people__list", &[("limit", Val::Int(-1))])).0, "limit");
    for i in 0..101 {
        person(&db, &format!("p-{i:03}"), "Someone");
    }
    assert_eq!(db.run("people__list", &[]).expect("a page of the cap").rows.len(), 100);
    let error = db.run("people__all", &[]).err().expect("more than the cap");
    assert_eq!(error, DbError::TooManyRows { statement: "people__all".to_string(), cap: 100 });
}

#[test]
fn a_limit_outside_the_range_is_capped_and_said() {
    let mut db = db();
    let notes = db.set_limits(Limits { max_rows: 5, max_text_bytes: 100_000_000, max_params: 64 });
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!(db.limits().max_rows, limits::ROWS_RANGE.0);
    assert_eq!(db.limits().max_text_bytes, limits::TEXT_RANGE.1);
}

#[test]
fn a_transaction_that_fails_rolls_back_and_the_error_comes_out() {
    let db = db();
    let result = db.transaction(&mut |tx: &mut dyn Tx| {
        tx.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::from("Ada"))])?;
        Err(DbError::Busy)
    });
    assert_eq!(result.err(), Some(DbError::Busy));
    assert_eq!(db.run("people__all", &[]).expect("reads").rows.len(), 0);
}

#[test]
fn a_transaction_that_panics_rolls_back_and_the_database_still_works() {
    let db = db();
    let result = db.transaction(&mut |tx: &mut dyn Tx| {
        tx.run("people__insert", &[("id", Val::from("p-1")), ("name", Val::from("Ada"))])?;
        let nothing: Option<()> = None;
        nothing.expect("a panic in the closure");
        Ok(())
    });
    assert!(matches!(result, Err(DbError::Sql(_))), "{result:?}");
    person(&db, "p-2", "Grace");
    assert_eq!(db.run("people__all", &[]).expect("reads").rows.len(), 1, "only the row after the panic");
}

#[test]
fn a_statement_with_questionmarks_runs_with_its_values_in_declared_order() {
    use crate::registry::{ParamDef, Statement};
    let statement = Statement {
        name: "named_by_age".to_string(),
        kind: StmtKind::Read,
        table: Some("people".to_string()),
        sql: vec!["SELECT name FROM people WHERE age >= ? AND age <= ? ORDER BY name".to_string()],
        params: vec![
            ParamDef { name: "from".to_string(), ty: ColType::Integer, optional: false, default: None },
            ParamDef { name: "to".to_string(), ty: ColType::Integer, optional: false, default: None },
        ],
        filters: Vec::new(),
        order_by: Vec::new(),
        returns: vec!["name".to_string()],
        writes: Vec::new(),
    };
    let db = LocalDb::in_memory(Registry::from_parts(vec![people()], vec![statement])).expect("opens");
    for (id, age) in [("a", 20), ("b", 30), ("c", 40)] {
        db.run("people__insert", &[("id", Val::from(id)), ("name", Val::from(id)), ("age", Val::Int(age))]).expect("inserts");
    }
    let rows = db.run("named_by_age", &[("to", Val::Int(35)), ("from", Val::Int(25))]).expect("reads");
    assert_eq!(rows.rows, vec![vec![Val::from("b")]]);
}

#[test]
fn a_static_list_does_not_run() {
    use crate::registry::Statement;
    let statement = Statement {
        name: "months".to_string(),
        kind: StmtKind::Static,
        table: None,
        sql: Vec::new(),
        params: Vec::new(),
        filters: Vec::new(),
        order_by: Vec::new(),
        returns: Vec::new(),
        writes: Vec::new(),
    };
    let db = LocalDb::in_memory(Registry::from_parts(Vec::new(), vec![statement])).expect("opens");
    assert!(matches!(db.run("months", &[]), Err(DbError::BadArgument { .. })));
}

#[test]
fn every_generated_statement_of_a_table_prepares() {
    let db = db();
    let report = db.prepare_all();
    assert_eq!(report.failed, Vec::<(String, String)>::new());
    assert!(report.prepared >= 16, "{report:?}");
    assert_eq!(report.texts, report.prepared);
}

#[test]
fn the_integrity_check_finds_nothing_in_a_healthy_database() {
    let db = db();
    person(&db, "p-1", "Ada");
    db.run("pets__insert", &[("id", Val::from("x-1")), ("owner_id", Val::from("p-1"))]).expect("inserts");
    db.integrity_check().expect("healthy");
}

#[cfg(unix)]
#[test]
fn the_database_folder_and_every_file_the_engine_makes_are_private_under_umask_002() {
    use azul_storage::testing::{assert_private_tree, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_database_folder_and_every_file_the_engine_makes_are_private_under_umask_002",
        |base| {
            let path = base.join("erp").join("data.db");
            let folder = path.parent().unwrap();
            {
                let db = LocalDb::open(&path, Registry::from_parts(vec![people()], Vec::new())).expect("opens");
                person(&db, "p-1", "Ada");
                assert_private_tree(folder);
            }
            assert!(folder.join("data.db-wal").exists(), "the log of the database is in the folder");
            assert_private_tree(folder);
            let again = LocalDb::open(&path, Registry::from_parts(vec![people()], Vec::new())).expect("opens again");
            let rows = again.run("people__get", &[("id", Val::from("p-1"))]).expect("reads");
            assert_eq!(rows.get(0, "name"), Some(&Val::from("Ada")));
            person(&again, "p-2", "Bob");
            assert_private_tree(folder);
        },
    );
}
