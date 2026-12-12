use super::*;

fn column(name: &str, ty: ColType) -> ColumnDef {
    ColumnDef { name: name.to_string(), ty, not_null: false, unique: false, default: None, fk: None, desc: None }
}

fn table(name: &str) -> TableDef {
    TableDef {
        name: name.to_string(),
        module: "accounting".to_string(),
        columns: vec![column("id", ColType::Text), column("amount", ColType::Money)],
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    }
}

fn statement(name: &str) -> Statement {
    Statement {
        name: name.to_string(),
        kind: StmtKind::ReadOne,
        table: Some("accounts".to_string()),
        sql: vec!["SELECT id FROM accounts WHERE id = ?".to_string()],
        params: vec![ParamDef { name: "id".to_string(), ty: ColType::Text, optional: false, default: None }],
        filters: Vec::new(),
        order_by: Vec::new(),
        returns: vec!["id".to_string()],
        writes: Vec::new(),
    }
}

#[test]
fn an_empty_registry_has_nothing() {
    let registry = Registry::empty();
    assert!(registry.table("accounts").is_none());
    assert!(registry.statement("get_account").is_none());
    assert_eq!(registry.tables().count(), 0);
    assert!(registry.ddl().is_empty());
}

#[test]
fn a_registry_of_parts_finds_its_tables_and_statements_by_name() {
    let registry = Registry::from_parts(vec![table("journal_lines"), table("accounts")], vec![statement("get_account")]);
    assert_eq!(registry.table("accounts").map(|t| t.module.as_str()), Some("accounting"));
    assert_eq!(registry.statement("get_account").map(|s| s.kind), Some(StmtKind::ReadOne));
    assert!(registry.table("nope").is_none());
    let names: Vec<&str> = registry.tables().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["accounts", "journal_lines"], "the tables come by name");
}

#[test]
fn a_second_table_of_one_name_replaces_the_first() {
    let mut second = table("accounts");
    second.module = "sales".to_string();
    let registry = Registry::from_parts(vec![table("accounts"), second], Vec::new());
    assert_eq!(registry.tables().count(), 1);
    assert_eq!(registry.table("accounts").map(|t| t.module.as_str()), Some("sales"));
}

#[test]
fn the_loader_says_it_is_not_built_yet() {
    let error = Registry::load(&DataSet::default()).err().expect("the loader is not built");
    assert_eq!(error, RegistryError::NotBuilt(ErpError::not_built("Registry::load", "L1")));
    assert!(error.to_string().contains("lane L1"), "{error}");
}

#[test]
fn a_data_set_finds_a_file_by_name() {
    let data = DataSet::new(vec![("schema.json".to_string(), "{}".to_string())]);
    assert_eq!(data.file("schema.json"), Some("{}"));
    assert_eq!(data.file("queries.json"), None);
}

#[test]
fn an_invalid_data_file_is_named_with_its_reason() {
    let error = RegistryError::Invalid { file: "schema.json".to_string(), why: "no tables".to_string() };
    assert_eq!(error.to_string(), "the data file schema.json does not fit: no tables");
}
