use super::*;
use crate::registry::{ColumnDef, SyncClass};

fn column(name: &str, ty: ColType) -> ColumnDef {
    ColumnDef { name: name.to_string(), ty, not_null: false, unique: false, default: None, fk: None, desc: None }
}

fn table(name: &str, columns: &[&str], pk: &[&str]) -> TableDef {
    TableDef {
        name: name.to_string(),
        module: "test".to_string(),
        columns: columns.iter().map(|c| column(c, ColType::Text)).collect(),
        pk: pk.iter().map(|k| (*k).to_string()).collect(),
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    }
}

fn param(name: &str) -> ParamDef {
    ParamDef { name: name.to_string(), ty: ColType::Text, optional: false, default: None }
}

fn filter(param: &str, column: &str, op: FilterOp) -> Filter {
    Filter { param: param.to_string(), column: column.to_string(), op }
}

#[test]
fn an_equality_filter_filters_nothing_when_the_parameter_is_null() {
    let text = predicates(&[filter("status", "je.status", FilterOp::Eq), filter("from", "je.entry_date", FilterOp::Ge)]).expect("fits");
    assert_eq!(text, "(:status IS NULL OR je.status = :status) AND (:from IS NULL OR je.entry_date >= :from)");
}

#[test]
fn several_like_filters_of_one_parameter_are_one_group() {
    let text = predicates(&[filter("q", "a", FilterOp::Like), filter("q", "b", FilterOp::Like)]).expect("fits");
    assert_eq!(text, "(:q IS NULL OR :q = '' OR (a LIKE '%' || :q || '%' OR b LIKE '%' || :q || '%'))");
}

#[test]
fn one_parameter_with_two_operators_is_refused() {
    assert!(predicates(&[filter("x", "a", FilterOp::Eq), filter("x", "b", FilterOp::Le)]).is_err());
}

#[test]
fn the_predicates_stand_right_after_where_1_equals_1() {
    let sql = "SELECT a FROM t WHERE 1=1 ORDER BY a";
    let out = inject_filters("f.json", "q", sql, &[filter("s", "a", FilterOp::Eq)]).expect("injects");
    assert_eq!(out, "SELECT a FROM t WHERE 1=1 AND (:s IS NULL OR a = :s) ORDER BY a");
    assert_eq!(inject_filters("f.json", "q", sql, &[]).expect("nothing to do"), sql);
}

#[test]
fn a_statement_with_filters_and_no_marker_is_refused() {
    let error = inject_filters("f.json", "q", "SELECT a FROM t", &[filter("s", "a", FilterOp::Eq)]).err().expect("refused");
    assert!(error.to_string().contains("WHERE 1=1"), "{error}");
}

#[test]
fn the_returned_columns_are_the_aliases_and_the_last_names() {
    let t = table("t", &["id", "name"], &["id"]);
    let sql = "SELECT t.id, t.name AS label, COUNT(*) AS n, CAST(x AS INTEGER) AS 'quoted alias' FROM t";
    assert_eq!(returned_columns(sql, Some(&t)), ["id", "label", "n", "quoted alias"]);
    assert_eq!(returned_columns("SELECT * FROM t", Some(&t)), ["id", "name"]);
    assert_eq!(returned_columns("SELECT DISTINCT a, b FROM t", None), ["a", "b"]);
    assert!(returned_columns("DELETE FROM t", None).is_empty());
}

#[test]
fn an_insert_names_the_parameters_of_its_primary_key() {
    let t = table("items", &["id", "name"], &["id"]);
    let params = [param("id"), param("name")];
    assert_eq!(
        insert_pk_params("INSERT INTO items (id, name) VALUES (:id, :name)", &t, &params),
        Some(vec!["id".to_string()])
    );
    assert_eq!(
        insert_pk_params("INSERT INTO items (name, id) VALUES (:name, COALESCE(:id, 'x'))", &t, &params),
        Some(vec!["id".to_string()])
    );
}

#[test]
fn a_batch_insert_names_the_key_in_the_array() {
    let t = table("lines", &["id", "entry_id"], &["id"]);
    let params = [param("lines")];
    let sql = "INSERT INTO lines (id, entry_id) SELECT json_extract(value, '$.id'), json_extract(value, '$.entry_id') FROM json_each(:lines)";
    assert_eq!(insert_pk_params(sql, &t, &params), Some(vec!["lines[].id".to_string()]));
}

#[test]
fn an_insert_whose_key_is_an_expression_names_nothing() {
    let t = table("items", &["id"], &["id"]);
    assert_eq!(insert_pk_params("INSERT INTO items (id) VALUES (lower(hex(randomblob(16))))", &t, &[param("x")]), None);
}

#[test]
fn an_update_and_a_delete_name_the_parameters_of_their_where() {
    let t = table("stock", &["product_id", "warehouse_id", "qty"], &["product_id", "warehouse_id"]);
    let params = [param("product_id"), param("warehouse_id"), param("qty")];
    assert_eq!(
        where_pk_params("UPDATE stock SET qty = :qty WHERE product_id = :product_id AND warehouse_id = :warehouse_id", &t, &params),
        Some(vec!["product_id".to_string(), "warehouse_id".to_string()])
    );
    assert_eq!(where_pk_params("DELETE FROM stock WHERE product_id = :product_id", &t, &params), None);
}

#[test]
fn the_children_of_a_with_many_query_come_in_the_three_shapes() {
    let nested: Value = serde_json::json!({"sql": {"parent": "SELECT 1", "children": {"lines": "SELECT 2", "notes": "SELECT 3"}}});
    let (parent, children) = with_many("f", "q", &nested).expect("fits");
    assert_eq!(parent, "SELECT 1");
    assert_eq!(children.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["lines", "notes"]);
    let single: Value = serde_json::json!({"sql": {"parent": "SELECT 1", "children": "SELECT 2"}});
    assert_eq!(with_many("f", "q", &single).expect("fits").1, [("children".to_string(), "SELECT 2".to_string())]);
    let top: Value = serde_json::json!({"parent": {"sql": "SELECT 1"}, "children": {"sql": "SELECT 2"}});
    assert_eq!(with_many("f", "q", &top).expect("fits").1, [("children".to_string(), "SELECT 2".to_string())]);
}

#[test]
fn the_group_of_common_json_is_flattened_and_a_query_is_not() {
    let group: Value = serde_json::json!({"name": "common", "auth": [{"name": "a", "type": "select"}], "ui": [{"name": "b", "type": "select"}]});
    assert_eq!(flatten(&group).len(), 2);
    let query: Value = serde_json::json!({"name": "q", "type": "select"});
    assert_eq!(flatten(&query).len(), 1);
}

#[test]
fn a_template_is_known_by_its_old_name() {
    assert_eq!(template_suffix("generic_get_by_id"), Some("get"));
    assert_eq!(template_suffix("ui_helper_get_list_for_select"), Some("list"));
    assert_eq!(template_suffix("no_such_thing"), None);
}

#[test]
fn a_parameter_of_the_type_money_is_an_amount_in_minor_units() {
    let query = serde_json::json!({
        "params": [
            {"name": "paid", "sql_type": "MONEY"},
            {"name": "hours", "sql_type": "NUMERIC"},
            {"name": "count", "sql_type": "INTEGER"}
        ]
    });
    let params = params_of("test.json", "q", &query, None, &BTreeMap::new()).expect("fits");
    let types: Vec<ColType> = params.iter().map(|p| p.ty).collect();
    assert_eq!(types, [ColType::Money, ColType::Real, ColType::Integer]);
}
