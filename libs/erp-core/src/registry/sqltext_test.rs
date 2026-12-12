use super::*;

#[test]
fn a_colon_inside_a_literal_is_no_placeholder() {
    assert_eq!(named_placeholders("SELECT strftime('%H:%M', :at) FROM t WHERE a = ':nope' AND b = :b"), ["at", "b"]);
}

#[test]
fn a_name_that_stands_twice_is_listed_twice() {
    assert_eq!(named_placeholders("WHERE (:q IS NULL OR a = :q)"), ["q", "q"]);
}

#[test]
fn numbering_gives_one_number_to_one_name() {
    let numbered = number_placeholders("UPDATE t SET a = :a, b = :b WHERE id = :id AND a <> :a");
    assert_eq!(numbered.sql, "UPDATE t SET a = ?1, b = ?2 WHERE id = ?3 AND a <> ?1");
    assert_eq!(numbered.names, ["a", "b", "id"]);
}

#[test]
fn numbering_leaves_literals_alone() {
    let numbered = number_placeholders("SELECT ':x', \"y:z\", :real");
    assert_eq!(numbered.sql, "SELECT ':x', \"y:z\", ?1");
    assert_eq!(numbered.names, ["real"]);
}

#[test]
fn a_statement_without_placeholders_is_unchanged() {
    let numbered = number_placeholders("SELECT 1");
    assert_eq!(numbered.sql, "SELECT 1");
    assert!(numbered.names.is_empty());
}

#[test]
fn a_positional_mark_is_found_outside_literals_only() {
    assert!(has_positional("SELECT * FROM t WHERE a = ?"));
    assert!(!has_positional("SELECT '?' FROM t"));
    assert_eq!(positional_count("a = ? AND b = ? AND c = '?'"), 2);
}

#[test]
fn a_keyword_is_found_at_the_top_level_only() {
    let sql = "SELECT a FROM t WHERE x IN (SELECT y FROM u ORDER BY y) ORDER BY a LIMIT 5";
    let order = top_level_keyword(sql, "ORDER");
    assert_eq!(order.len(), 1);
    assert_eq!(sql.get(order[0]..order[0] + 8), Some("ORDER BY"));
    assert_eq!(top_level_keyword(sql, "FROM").len(), 1);
    assert!(top_level_keyword("SELECT 'ORDER' AS x", "ORDER").is_empty());
    assert!(top_level_keyword("SELECT preorder FROM t", "ORDER").is_empty());
}

#[test]
fn a_list_splits_at_the_commas_outside_brackets() {
    let parts = split_top_level("a, COALESCE(b, c), 'x,y', d", b',');
    assert_eq!(parts, ["a", " COALESCE(b, c)", " 'x,y'", " d"]);
}

#[test]
fn the_matching_bracket_is_found() {
    let text = "f(a, g(b), 'x)') + 1";
    let close = matching_paren(text, 1).expect("the bracket closes");
    assert!(text.get(close..).is_some_and(|rest| rest.starts_with(") + 1")));
    assert_eq!(matching_paren("f(a", 1), None);
}

#[test]
fn an_array_parameter_is_found_in_json_each() {
    assert_eq!(json_each_params("SELECT value FROM json_each(:lines) WHERE 1 IN (SELECT value FROM json_each( :other))"), ["lines", "other"]);
    assert!(json_each_params("SELECT 'json_each(:x)'").is_empty());
}

#[test]
fn a_query_returns_rows_and_a_write_does_not() {
    assert!(returns_rows("  SELECT 1"));
    assert!(returns_rows("with a as (select 1) select * from a"));
    assert!(!returns_rows("INSERT INTO t VALUES (1)"));
    assert!(!returns_rows("UPDATE t SET a = 1"));
}
