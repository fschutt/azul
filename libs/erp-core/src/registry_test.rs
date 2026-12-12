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
fn the_loader_names_the_file_that_is_missing() {
    let error = Registry::load(&DataSet::default()).err().expect("an empty data set has no schema");
    assert_eq!(
        error,
        RegistryError::Invalid { file: "schema.json".to_string(), why: "the file is not in the data set".to_string() }
    );
}

#[test]
fn a_file_that_is_not_json_is_named_with_its_reason() {
    let data = DataSet::new(vec![("schema.json".to_string(), "{ not json".to_string())]);
    let error = Registry::load(&data).err().expect("not JSON");
    assert!(matches!(&error, RegistryError::Invalid { file, why } if file == "schema.json" && why.starts_with("it is not JSON")), "{error}");
}

#[test]
fn a_registry_of_parts_gets_the_generated_statements_of_its_tables() {
    let registry = Registry::from_parts(vec![table("accounts")], Vec::new());
    for op in ["get", "list", "insert", "update", "delete", "all", "count", "exists"] {
        assert!(registry.statement(&format!("accounts__{op}")).is_some(), "accounts__{op}");
    }
    assert!(registry.statement("accounts__soft_delete").is_none(), "the table has no is_active column");
}

#[test]
fn a_given_statement_replaces_the_generated_one_of_its_name() {
    let mut own = statement("accounts__get");
    own.sql = vec!["SELECT 1".to_string()];
    let registry = Registry::from_parts(vec![table("accounts")], vec![own]);
    assert_eq!(registry.statement("accounts__get").map(|s| s.sql.clone()), Some(vec!["SELECT 1".to_string()]));
}

#[test]
fn the_ddl_of_a_table_is_a_create_table_with_its_key() {
    let registry = Registry::from_parts(vec![table("accounts")], Vec::new());
    assert_eq!(
        registry.ddl(),
        ["CREATE TABLE IF NOT EXISTS accounts (id TEXT, amount INTEGER, PRIMARY KEY (id))".to_string()]
    );
}

#[test]
fn a_table_is_created_after_the_table_its_foreign_key_points_at() {
    let mut child = table("child");
    child.columns.push(ColumnDef {
        name: "parent_id".to_string(),
        ty: ColType::Text,
        not_null: false,
        unique: false,
        default: None,
        fk: Some(("zparent".to_string(), "id".to_string())),
        desc: None,
    });
    let registry = Registry::from_parts(vec![child, table("zparent")], Vec::new());
    assert_eq!(registry.create_order(), ["zparent", "child"]);
    let ddl = registry.ddl();
    assert!(ddl[0].contains("zparent"), "{ddl:?}");
    assert!(ddl[1].contains("FOREIGN KEY (parent_id) REFERENCES zparent(id)"), "{ddl:?}");
}

fn pointing_at(name: &str, target: &str) -> TableDef {
    let mut t = table(name);
    t.columns.push(ColumnDef {
        name: format!("{target}_id"),
        ty: ColType::Text,
        not_null: false,
        unique: false,
        default: None,
        fk: Some((target.to_string(), "id".to_string())),
        desc: None,
    });
    t
}

#[test]
fn a_table_that_only_points_at_a_cycle_waits_for_the_cycle() {
    // users and employees point at each other. "a_checkout" comes first by name and points at
    // employees: it must not be the table that breaks the cycle.
    let registry = Registry::from_parts(
        vec![pointing_at("a_checkout", "employees"), pointing_at("users", "employees"), pointing_at("employees", "users")],
        Vec::new(),
    );
    let order = registry.create_order();
    let at = |name: &str| order.iter().position(|n| n == name).expect("is in the order");
    assert!(at("employees") < at("a_checkout"), "{order:?}");
    assert_ne!(order.first().map(String::as_str), Some("a_checkout"), "{order:?}");
    assert_eq!(order.len(), 3);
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
