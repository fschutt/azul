use super::*;
use crate::registry::SyncClass;

fn column(name: &str, ty: ColType, not_null: bool, default: Option<&str>) -> ColumnDef {
    ColumnDef { name: name.to_string(), ty, not_null, unique: false, default: default.map(str::to_string), fk: None, desc: None }
}

fn people() -> TableDef {
    TableDef {
        name: "people".to_string(),
        module: "test".to_string(),
        columns: vec![
            column("email", ColType::Text, false, None),
            column("id", ColType::Text, true, None),
            column("is_active", ColType::Integer, true, Some("1")),
            column("name", ColType::Text, true, None),
            column("password_hash", ColType::Text, false, None),
            column("salary", ColType::Money, false, None),
            column("updated_at", ColType::Text, true, Some("CURRENT_TIMESTAMP")),
        ],
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    }
}

fn find(name: &str) -> Statement {
    all(&people()).into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no statement {name}"))
}

#[test]
fn every_table_gets_its_statements() {
    let names: Vec<String> = all(&people()).into_iter().map(|s| s.name).collect();
    for op in ["get", "exists", "list", "count", "all", "insert", "update", "delete", "soft_delete"] {
        assert!(names.contains(&format!("people__{op}")), "people__{op} is missing from {names:?}");
    }
}

#[test]
fn a_table_without_is_active_has_no_soft_delete() {
    let mut table = people();
    table.columns.retain(|c| c.name != "is_active");
    assert!(all(&table).iter().all(|s| !s.name.ends_with("__soft_delete")));
}

#[test]
fn a_table_of_only_key_columns_has_no_update() {
    let table = TableDef {
        name: "links".to_string(),
        module: "test".to_string(),
        columns: vec![column("a", ColType::Text, true, None), column("b", ColType::Text, true, None)],
        pk: vec!["a".to_string(), "b".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    };
    let names: Vec<String> = all(&table).into_iter().map(|s| s.name).collect();
    assert!(!names.contains(&"links__update".to_string()));
    assert!(names.contains(&"links__delete".to_string()));
}

#[test]
fn get_reads_by_the_whole_primary_key() {
    let get = find("people__get");
    assert_eq!(get.kind, StmtKind::ReadOne);
    assert!(get.sql[0].ends_with("FROM people WHERE id = :id"), "{}", get.sql[0]);
    assert_eq!(get.returns.len(), 7);
}

#[test]
fn insert_takes_the_default_of_a_column_that_is_left_out() {
    let insert = find("people__insert");
    assert!(insert.sql[0].contains("COALESCE(:is_active, 1)"), "{}", insert.sql[0]);
    assert!(insert.sql[0].contains("COALESCE(:updated_at, CURRENT_TIMESTAMP)"), "{}", insert.sql[0]);
    let required: Vec<&str> = insert.params.iter().filter(|p| !p.optional).map(|p| p.name.as_str()).collect();
    assert_eq!(required, ["id", "name"], "a NOT NULL column without a default is required");
    assert_eq!(insert.writes, vec![WriteTarget { table: "people".to_string(), pk_params: vec!["id".to_string()] }]);
}

#[test]
fn update_changes_only_the_columns_that_are_given() {
    let update = find("people__update");
    assert!(update.sql[0].contains("name = CASE WHEN :name__set = 1 THEN :name ELSE name END"), "{}", update.sql[0]);
    assert!(
        update.sql[0].contains("updated_at = CASE WHEN :updated_at__set = 1 THEN :updated_at ELSE CURRENT_TIMESTAMP END"),
        "{}",
        update.sql[0]
    );
    assert!(update.sql[0].ends_with("WHERE id = :id"));
    assert!(!update.params.iter().find(|p| p.name == "id").map_or(true, |p| p.optional), "the key is required");
    assert!(update.params.iter().filter(|p| p.name != "id").all(|p| p.optional));
}

#[test]
fn list_filters_by_column_and_searches_the_text_columns() {
    let list = find("people__list");
    assert!(list.sql[0].contains("WHERE 1=1 AND (:email IS NULL OR email = :email)"), "{}", list.sql[0]);
    assert!(list.sql[0].contains("(:q IS NULL OR :q = '' OR (email LIKE"), "{}", list.sql[0]);
    assert!(list.sql[0].ends_with("ORDER BY id LIMIT :limit OFFSET :offset"), "{}", list.sql[0]);
    assert!(!list.sql[0].contains("password_hash"), "a secret column is neither filtered nor searched");
    assert!(!list.filters.iter().any(|f| f.column == "id" && f.op == FilterOp::Like), "an id is not searched");
    assert!(!list.order_by.iter().any(|c| c == "password_hash"));
    assert!(list.order_by.iter().any(|c| c == "salary"));
    let names: Vec<&str> = list.params.iter().map(|p| p.name.as_str()).collect();
    for expected in ["q", "limit", "offset", "sort_by", "sort_order"] {
        assert!(names.contains(&expected), "{expected} is not a parameter of the list: {names:?}");
    }
}

#[test]
fn count_has_the_same_filters_and_no_page() {
    let count = find("people__count");
    assert!(count.sql[0].starts_with("SELECT COUNT(*) AS total FROM people WHERE 1=1 AND"), "{}", count.sql[0]);
    assert!(!count.params.iter().any(|p| p.name == "limit"));
}

#[test]
fn a_stub_is_the_generated_statement_under_its_old_name() {
    let table = people();
    let stub = stub(&table, "insert", "hr_create_person").expect("generated");
    assert_eq!(stub.name, "hr_create_person");
    assert!(stub.sql[0].starts_with("INSERT INTO people"));
    assert!(super::stub(&table, "nonsense", "x").is_none());
}

#[test]
fn the_money_column_keeps_its_type_in_the_parameters() {
    let list = find("people__list");
    assert_eq!(list.params.iter().find(|p| p.name == "salary").map(|p| p.ty), Some(ColType::Money));
}
