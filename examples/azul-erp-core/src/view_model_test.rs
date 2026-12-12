use super::*;

fn record() -> GenericRecord {
    GenericRecord {
        table: "invoices".to_string(),
        row: vec![("id".to_string(), Val::from("inv-1")), ("total".to_string(), Val::Int(119_000))],
    }
}

#[test]
fn a_record_gives_a_value_by_column() {
    let record = record();
    assert_eq!(record.get("id"), Some(&Val::Text("inv-1".to_string())));
    assert_eq!(record.get("total"), Some(&Val::Int(119_000)));
    assert_eq!(record.get("colour"), None);
}

#[test]
fn a_list_query_holds_filters_a_sort_and_a_page() {
    let query = ListQuery {
        filters: vec![("status".to_string(), "POSTED".to_string())],
        sort: Some(("issue_date".to_string(), true)),
        limit: 50,
        offset: 100,
    };
    assert_eq!(query.clone(), query);
    assert_eq!(query.sort.as_ref().map(|(column, descending)| (column.as_str(), *descending)), Some(("issue_date", true)));
}
