use super::*;

use crate::mem_db::MemDb;
use crate::registry::SyncClass;
use serde_json::json;

fn column(name: &str, ty: ColType, not_null: bool, default: Option<&str>, fk: Option<(&str, &str)>) -> ColumnDef {
    ColumnDef {
        name: name.to_string(),
        ty,
        not_null,
        unique: false,
        default: default.map(str::to_string),
        fk: fk.map(|(t, c)| (t.to_string(), c.to_string())),
        desc: None,
    }
}

fn table(name: &str, columns: Vec<ColumnDef>) -> TableDef {
    TableDef {
        name: name.to_string(),
        module: "test".to_string(),
        columns,
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    }
}

/// `groups` point at themselves (a parent), `members` point at groups, `leaders` and `teams` point
/// at each other (a cycle).
fn registry() -> Registry {
    let groups = table(
        "groups",
        vec![
            column("id", ColType::Text, true, None, None),
            column("name", ColType::Text, true, None, None),
            column("parent_id", ColType::Text, false, None, Some(("groups", "id"))),
        ],
    );
    let members = table(
        "members",
        vec![
            column("group_id", ColType::Text, true, None, Some(("groups", "id"))),
            column("id", ColType::Text, true, None, None),
            column("pay", ColType::Money, false, None, None),
            column("score", ColType::Real, false, None, None),
            column("status", ColType::Text, true, Some("'NEW'"), None),
            column("updated_at", ColType::Text, true, Some("CURRENT_TIMESTAMP"), None),
        ],
    );
    let leaders = table(
        "leaders",
        vec![
            column("id", ColType::Text, true, None, None),
            column("team_id", ColType::Text, false, None, Some(("teams", "id"))),
            column("updated_at", ColType::Text, true, Some("CURRENT_TIMESTAMP"), None),
        ],
    );
    let teams = table(
        "teams",
        vec![column("id", ColType::Text, true, None, None), column("leader_id", ColType::Text, false, None, Some(("leaders", "id")))],
    );
    Registry::from_parts(vec![groups, members, leaders, teams], Vec::new())
}

fn db() -> MemDb {
    MemDb::new(registry()).expect("opens")
}

fn tables(value: serde_json::Value) -> TableMap {
    serde_json::from_value(value).expect("a table map")
}

#[test]
fn the_tables_function_takes_any_database() {
    let boxed: Box<dyn ErpDb> = Box::new(db());
    assert!(load_tables(boxed.as_ref(), &TableMap::new()).is_ok());
    assert!(dump_tables(boxed.as_ref()).expect("dumps").is_empty());
}

#[test]
fn an_error_names_the_table_the_row_and_the_column() {
    let error = SceneError::WrongType {
        table: "invoices".to_string(),
        row: 3,
        column: "total".to_string(),
        why: "an integer is needed".to_string(),
    };
    assert_eq!(error.to_string(), "invoices, row 3, column total: an integer is needed");
    assert!(SceneError::UnknownTable("ledger".to_string()).to_string().contains("ledger"));
    let unknown = SceneError::UnknownColumn { table: "invoices".to_string(), column: "colour".to_string() };
    assert_eq!(unknown.to_string(), "the table invoices has no column colour");
}

#[test]
fn a_database_error_becomes_a_scene_error() {
    let error: SceneError = DbError::Busy.into();
    assert_eq!(error, SceneError::Db(DbError::Busy));
}

#[test]
fn rows_go_in_and_come_out_the_same() {
    let db = db();
    let scene = tables(json!({
        "groups": [{"id": "g-1", "name": "Root", "parent_id": null}],
        "members": [
            {"id": "m-1", "group_id": "g-1", "pay": 250000, "score": 1.5, "status": "OLD", "updated_at": "2026-01-02 03:04:05"},
            {"id": "m-2", "group_id": "g-1", "pay": null, "score": null, "status": "NEW", "updated_at": "2026-01-03 03:04:05"}
        ]
    }));
    load_tables(&db, &scene).expect("loads");
    assert_eq!(dump_tables(&db).expect("dumps"), scene);
}

#[test]
fn a_dump_leaves_out_the_tables_without_rows() {
    let db = db();
    load_tables(&db, &tables(json!({"groups": [{"id": "g-1", "name": "Root"}]}))).expect("loads");
    let dumped = dump_tables(&db).expect("dumps");
    assert_eq!(dumped.keys().collect::<Vec<_>>(), ["groups"]);
    assert_eq!(dumped["groups"][0]["parent_id"], serde_json::Value::Null, "every column is there, a NULL is null");
}

#[test]
fn a_column_left_out_takes_its_default() {
    let db = db();
    load_tables(&db, &tables(json!({"groups": [{"id": "g-1", "name": "Root"}], "members": [{"id": "m-1", "group_id": "g-1"}]}))).expect("loads");
    let dumped = dump_tables(&db).expect("dumps");
    assert_eq!(dumped["members"][0]["status"], json!("NEW"));
    assert!(dumped["members"][0]["updated_at"].is_string());
}

#[test]
fn a_child_listed_before_its_parent_is_written_after_it() {
    let db = db();
    let scene = tables(json!({
        "groups": [
            {"id": "g-3", "name": "Leaf", "parent_id": "g-2"},
            {"id": "g-2", "name": "Branch", "parent_id": "g-1"},
            {"id": "g-1", "name": "Root"}
        ],
        "members": [{"id": "m-1", "group_id": "g-3"}]
    }));
    load_tables(&db, &scene).expect("the order is found");
    assert_eq!(db.run("groups__all", &[]).expect("reads").rows.len(), 3);
}

#[test]
fn two_tables_that_point_at_each_other_are_patched_after_the_rows_are_there() {
    let db = db();
    let scene = tables(json!({
        "leaders": [{"id": "l-1", "team_id": "t-1", "updated_at": "2026-02-01 00:00:00"}],
        "teams": [{"id": "t-1", "leader_id": "l-1"}]
    }));
    load_tables(&db, &scene).expect("the cycle is broken");
    assert_eq!(dump_tables(&db).expect("dumps"), scene, "the patch keeps updated_at as it came");
    db.integrity_check().expect("no row points at nothing");
}

#[test]
fn an_unknown_table_is_named_and_nothing_is_written() {
    let db = db();
    let scene = tables(json!({"groups": [{"id": "g-1", "name": "Root"}], "ledger": [{"id": "x"}]}));
    assert_eq!(load_tables(&db, &scene), Err(SceneError::UnknownTable("ledger".to_string())));
    assert!(dump_tables(&db).expect("dumps").is_empty());
}

#[test]
fn an_unknown_column_is_named_with_its_table() {
    let scene = tables(json!({"groups": [{"id": "g-1", "name": "Root", "colour": "red"}]}));
    assert_eq!(
        load_tables(&db(), &scene),
        Err(SceneError::UnknownColumn { table: "groups".to_string(), column: "colour".to_string() })
    );
}

#[test]
fn a_value_of_the_wrong_type_is_named_with_table_row_and_column() {
    let scene = tables(json!({
        "groups": [{"id": "g-1", "name": "Root"}],
        "members": [{"id": "m-1", "group_id": "g-1"}, {"id": "m-2", "group_id": "g-1", "pay": 19.99}]
    }));
    match load_tables(&db(), &scene) {
        Err(SceneError::WrongType { table, row, column, why }) => {
            assert_eq!((table.as_str(), row, column.as_str()), ("members", 1, "pay"));
            assert!(why.contains("minor units"), "{why}");
        }
        other => panic!("a wrong type was expected: {other:?}"),
    }
    let flag = tables(json!({"members": [{"id": "m-1", "group_id": "g-1", "status": true}]}));
    assert!(matches!(load_tables(&db(), &flag), Err(SceneError::WrongType { .. })), "a flag is 0 or 1, not a boolean");
}

#[test]
fn a_column_that_must_have_a_value_and_has_none_is_named() {
    let scene = tables(json!({"groups": [{"id": "g-1"}]}));
    match load_tables(&db(), &scene) {
        Err(SceneError::WrongType { table, column, .. }) => assert_eq!((table.as_str(), column.as_str()), ("groups", "name")),
        other => panic!("a wrong type was expected: {other:?}"),
    }
}

#[test]
fn a_row_that_points_at_nothing_is_refused_by_the_database_and_nothing_stays() {
    let db = db();
    let scene = tables(json!({
        "groups": [{"id": "g-1", "name": "Root"}],
        "members": [{"id": "m-1", "group_id": "nobody"}]
    }));
    assert!(matches!(load_tables(&db, &scene), Err(SceneError::Db(DbError::Constraint(_)))));
    assert!(dump_tables(&db).expect("dumps").is_empty(), "one transaction: the group is not there either");
}
