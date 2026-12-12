//! The shipped data loads into one registry, and the registry says what the old schema said.
//!
//! The golden file `data/schema_columns.golden.json` is `PRAGMA table_info` of the 178 tables of the
//! old database. The registry differs from it in the ways `data/SCRUB.md` lists: no `tenant_id`,
//! money columns are INTEGER, every other NUMERIC column is REAL, and the asset tables have the
//! columns of the asset record kinds.

use std::collections::{BTreeMap, BTreeSet};

use azul_erp_core::{ColType, DataSet, Registry, RegistryError, StmtKind, SyncClass};
use serde_json::Value;

const GOLDEN: &str = include_str!("../data/schema_columns.golden.json");
const MONEY: &str = include_str!("../data/money_columns.json");

fn registry() -> Registry {
    Registry::embedded().expect("the shipped data loads")
}

/// The tables of the golden file that the asset work changed: the golden columns must all be there,
/// the table may have more.
const GROWN: [&str; 2] = ["fixed_assets", "maintenance_logs"];

/// The columns of `fixed_assets` that the golden file has under an old name (`category` and `location`
/// are `category_id` and `location_id` now).
const RENAMED: [&str; 2] = ["category", "location"];

/// The ledger account columns of `fixed_assets`, NOT NULL in the golden file and nullable now.
const ACCOUNTS: [&str; 3] = ["asset_account_id", "depreciation_account_id", "accumulated_depreciation_account_id"];

/// The tables that are new since the golden file was taken.
const NEW_TABLES: [&str; 3] = ["asset_categories", "asset_checkouts", "asset_locations"];

fn money_columns() -> BTreeSet<String> {
    let doc: Value = serde_json::from_str(MONEY).expect("the money file is JSON");
    doc["columns"]
        .as_array()
        .expect("a list of columns")
        .iter()
        .map(|v| v.as_str().expect("a text").to_string())
        .collect()
}

#[test]
fn the_shipped_data_loads_with_the_counts_of_the_schema() {
    let reg = registry();
    assert_eq!(reg.tables().count(), 181, "tables");
    assert_eq!(reg.tables().map(|t| t.columns.len()).sum::<usize>(), 1767, "columns, without tenant_id");
    assert_eq!(reg.foreign_keys().len(), 344, "foreign keys, without those to tenant_settings");
    assert_eq!(reg.tables().map(|t| t.indices.len()).sum::<usize>(), 285, "index entries, without the tenant_id one");
    assert_eq!(reg.dropped_tenant_tables().len(), 173, "tables that had a tenant_id");
    assert_eq!(reg.templates().len(), 5, "template queries");
    let kinds: Vec<&str> = reg.ddl_objects().iter().map(|o| o.kind).collect();
    assert_eq!(kinds.iter().filter(|k| **k == "table").count(), 181);
    assert_eq!(kinds.iter().filter(|k| **k == "index").count(), 285);
    assert_eq!(kinds.iter().filter(|k| **k == "trigger").count(), 7);
    assert_eq!(reg.ddl().len(), 181 + 285 + 7);
}

#[test]
fn no_table_keeps_a_tenant_column() {
    let reg = registry();
    for table in reg.tables() {
        assert!(table.columns.iter().all(|c| c.name != "tenant_id"), "{} still has tenant_id", table.name);
        assert!(!table.indices.iter().any(|i| i.iter().any(|c| c == "tenant_id")), "{} indexes tenant_id", table.name);
    }
    assert!(reg.table("tenant_settings").is_some(), "the settings table stays");
}

#[test]
fn every_table_equals_the_golden_column_list() {
    let reg = registry();
    let golden: BTreeMap<String, Vec<(String, String, i64, i64)>> = {
        let doc: Value = serde_json::from_str(GOLDEN).expect("the golden file is JSON");
        doc.as_object()
            .expect("an object")
            .iter()
            .map(|(table, columns)| {
                let list = columns
                    .as_array()
                    .expect("a list")
                    .iter()
                    .map(|c| {
                        (
                            c[0].as_str().expect("name").to_string(),
                            c[1].as_str().expect("type").to_string(),
                            c[2].as_i64().expect("not null"),
                            c[3].as_i64().expect("pk"),
                        )
                    })
                    .collect();
                (table.clone(), list)
            })
            .collect()
    };
    assert_eq!(golden.len(), 178);
    let money = money_columns();
    let mut checked = 0;
    for (table, columns) in &golden {
        let def = reg.table(table).unwrap_or_else(|| panic!("the golden table {table} is not in the registry"));
        let expected: Vec<(String, ColType, bool, bool)> = columns
            .iter()
            .filter(|(name, ..)| name != "tenant_id")
            .map(|(name, sql_type, not_null, pk)| {
                let ty = match sql_type.as_str() {
                    "TEXT" => ColType::Text,
                    "INTEGER" => ColType::Integer,
                    "NUMERIC" | "DECIMAL(15,2)" if money.contains(&format!("{table}.{name}")) => ColType::Money,
                    "NUMERIC" | "DECIMAL(15,2)" => ColType::Real,
                    other => panic!("{table}.{name}: the golden type {other} is unknown"),
                };
                (name.clone(), ty, *not_null != 0, *pk > 0)
            })
            .collect();
        let mut found: Vec<(String, ColType, bool, bool)> = def
            .columns
            .iter()
            .map(|c| (c.name.clone(), c.ty, c.not_null, def.pk.contains(&c.name)))
            .collect();
        if GROWN.iter().any(|g| *g == &table[..]) {
            found.retain(|(name, ..)| expected.iter().any(|(n, ..)| n == name));
        }
        let mut expected: Vec<(String, ColType, bool, bool)> = expected
            .into_iter()
            .filter(|(name, ..)| !(table == "fixed_assets" && RENAMED.contains(&&name[..])))
            .map(|(name, ty, not_null, pk)| {
                // The three ledger accounts of an asset are assigned when depreciation posts.
                let nullable_now = table == "fixed_assets" && ACCOUNTS.contains(&&name[..]);
                (name, ty, not_null && !nullable_now, pk)
            })
            .collect();
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(found, expected, "the columns of {table}");
        checked += 1;
    }
    assert_eq!(checked, 178);
    for table in NEW_TABLES {
        assert!(reg.table(table).is_some(), "the new table {table} is there");
    }
    assert_eq!(reg.tables().count(), golden.len() + NEW_TABLES.len());
}

#[test]
fn the_asset_tables_have_the_columns_of_the_record_kinds() {
    let reg = registry();
    let names = |t: &str| -> BTreeSet<String> {
        reg.table(t).unwrap_or_else(|| panic!("{t} is a table")).columns.iter().map(|c| c.name.clone()).collect()
    };
    for (table, wanted) in [
        ("asset_categories", vec!["id", "name", "useful_life_years", "depreciation_method", "notes"]),
        ("asset_locations", vec!["id", "name", "address", "notes"]),
        ("asset_checkouts", vec!["id", "asset_id", "custodian", "checked_out", "due_date", "checked_in", "note"]),
        (
            "fixed_assets",
            vec![
                "id",
                "asset_number",
                "name",
                "category_id",
                "location_id",
                "custodian",
                "declining_rate_bp",
                "maintenance_interval_months",
                "notes",
            ],
        ),
        ("maintenance_logs", vec!["id", "asset_id", "maintenance_date", "description", "cost", "kind", "performed_by"]),
    ] {
        let have = names(table);
        for column in wanted {
            assert!(have.contains(column), "{table} has no column {column}");
        }
    }
}

#[test]
fn money_columns_are_integers_and_the_other_numbers_are_reals() {
    let reg = registry();
    let money = money_columns();
    assert_eq!(money.len(), 86);
    let mut found = BTreeSet::new();
    for table in reg.tables() {
        for column in &table.columns {
            if column.ty == ColType::Money {
                found.insert(format!("{}.{}", table.name, column.name));
            }
        }
    }
    assert_eq!(found, money, "the Money columns of the registry are the entries of the money file");
}

#[test]
fn every_foreign_key_points_at_a_key_that_exists() {
    let reg = registry();
    let mut checked = 0;
    for (table, column, target, target_column) in reg.foreign_keys() {
        let def = reg.table(&target).unwrap_or_else(|| panic!("{table}.{column} points at the missing table {target}"));
        let col = def
            .columns
            .iter()
            .find(|c| c.name == target_column)
            .unwrap_or_else(|| panic!("{table}.{column} points at the missing column {target}.{target_column}"));
        let is_key = def.pk == [target_column.clone()] || col.unique;
        assert!(is_key, "{table}.{column} points at {target}.{target_column}, which is no key");
        checked += 1;
    }
    assert_eq!(checked, 344);
}

#[test]
fn every_table_has_a_primary_key_and_its_columns_are_in_name_order() {
    let reg = registry();
    for table in reg.tables() {
        assert!(!table.pk.is_empty(), "{} has no primary key", table.name);
        for key in &table.pk {
            assert!(table.columns.iter().any(|c| &c.name == key), "{}: the key column {key} is not a column", table.name);
        }
        let names: Vec<&String> = table.columns.iter().map(|c| &c.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "the columns of {} are sorted by name", table.name);
    }
}

#[test]
fn the_sync_classes_are_the_ones_of_the_design() {
    let reg = registry();
    for name in ["journal_lines", "stock_movements", "stock_movement_lots", "audit_logs", "payments_made", "payments_received"] {
        assert_eq!(reg.table(name).map(|t| t.sync), Some(SyncClass::Append), "{name}");
    }
    assert_eq!(reg.table("stock_levels").map(|t| t.sync), Some(SyncClass::Derived));
    assert_eq!(reg.table("invoices").map(|t| t.sync), Some(SyncClass::Rows));
    assert_eq!(reg.tables().filter(|t| t.sync == SyncClass::Append).count(), 6);
    assert_eq!(reg.tables().filter(|t| t.sync == SyncClass::Derived).count(), 1);
    assert_eq!(reg.table("journal_entries").map(|t| t.audited), Some(true));
    assert_eq!(reg.table("maintenance_logs").map(|t| t.audited), Some(true));
}

#[test]
fn every_table_has_its_generated_statements() {
    let reg = registry();
    for table in reg.tables() {
        let t = &table.name;
        for op in ["get", "exists", "list", "count", "all", "insert", "delete"] {
            let name = format!("{t}__{op}");
            assert!(reg.statement(&name).is_some(), "{name} is not registered");
        }
        let only_key = table.columns.iter().all(|c| table.pk.contains(&c.name));
        assert_eq!(reg.statement(&format!("{t}__update")).is_some(), !only_key, "{t}__update");
        let soft = table.columns.iter().any(|c| c.name == "is_active");
        assert_eq!(reg.statement(&format!("{t}__soft_delete")).is_some(), soft, "{t}__soft_delete");
    }
}

#[test]
fn the_statements_of_the_query_files_are_registered_and_have_no_positional_placeholder() {
    let reg = registry();
    let mut named = 0;
    for statement in reg.statements() {
        for sql in &statement.sql {
            assert!(!sql.contains('?'), "{} has a positional placeholder: {sql}", statement.name);
            assert!(!sql.contains("${"), "{} has a template placeholder: {sql}", statement.name);
        }
        if !statement.name.contains("__") || statement.name.starts_with("system_") {
            named += 1;
        }
    }
    assert!(named > 300, "only {named} statements come from the query files");
    for name in ["auth_get_user_by_id", "admin_replace_permissions_for_role", "accounting_list_journal_entries_paginated"] {
        assert!(reg.statement(name).is_some(), "{name} is not registered");
    }
    let transaction = reg.statement("admin_replace_permissions_for_role").expect("registered");
    assert_eq!(transaction.kind, StmtKind::Transaction);
    assert_eq!(transaction.sql.len(), 2);
}

#[test]
fn a_template_query_is_the_generated_statement_of_a_table() {
    let reg = registry();
    let mut names: Vec<&String> = reg.templates().iter().collect();
    names.sort();
    assert_eq!(
        names,
        [
            "generic_check_existence_by_id",
            "generic_get_by_id",
            "generic_hard_delete_by_id",
            "generic_soft_delete_by_id",
            "ui_helper_get_list_for_select"
        ]
    );
    for (template, op) in [
        ("generic_get_by_id", "get"),
        ("generic_check_existence_by_id", "exists"),
        ("generic_hard_delete_by_id", "delete"),
        ("ui_helper_get_list_for_select", "list"),
    ] {
        let statement = reg.generic(template, "fixed_assets").expect("a generated statement");
        assert_eq!(statement.name, format!("fixed_assets__{op}"));
        assert!(reg.statement(template).is_none(), "{template} is no statement: it has a ${{table}}");
    }
    assert_eq!(reg.generic("generic_soft_delete_by_id", "users").map(|s| s.name.as_str()), Some("users__soft_delete"));
    assert!(reg.generic("nonsense", "users").is_none());
}

#[test]
fn a_data_set_that_does_not_fit_fails_with_the_name_of_the_file() {
    let full = DataSet::embedded();
    let without = |name: &str| DataSet::new(full.files.iter().filter(|(n, _)| n != name).cloned().collect());
    match Registry::load(&without("schema.json")) {
        Err(RegistryError::Invalid { file, .. }) => assert_eq!(file, "schema.json"),
        other => panic!("a missing schema was expected to fail, got {:?}", other.map(|r| r.tables().count())),
    }
    let broken = |name: &str, text: &str| {
        DataSet::new(full.files.iter().map(|(n, t)| (n.clone(), if n == name { text.to_string() } else { t.clone() })).collect())
    };
    match Registry::load(&broken("money_columns.json", "{ not json")) {
        Err(RegistryError::Invalid { file, why }) => {
            assert_eq!(file, "money_columns.json");
            assert!(why.contains("JSON"), "{why}");
        }
        other => panic!("broken JSON was expected to fail, got {:?}", other.map(|r| r.tables().count())),
    }
    // An entry of the money file that names no NUMERIC column is an error, not a silent skip.
    let money = r#"{"columns": ["users.no_such_column"]}"#;
    match Registry::load(&broken("money_columns.json", money)) {
        Err(RegistryError::Invalid { file, .. }) => assert_eq!(file, "money_columns.json"),
        other => panic!("an unused money entry was expected to fail, got {:?}", other.map(|r| r.tables().count())),
    }
    // A query file that uses a parameter it does not declare names itself.
    let text = full.file("queries/hr.json").expect("the file is there").replace(":employee_id", ":nobody_declared_this");
    match Registry::load(&broken("queries/hr.json", &text)) {
        Err(RegistryError::Invalid { file, .. }) => assert!(file.contains("hr") || file == "queries", "{file}"),
        other => panic!("an undeclared parameter was expected to fail, got {:?}", other.map(|r| r.tables().count())),
    }
}

#[test]
fn the_columns_that_lock_a_row_are_known() {
    let reg = registry();
    let locked = reg.locked_columns();
    assert_eq!(locked.len(), 1);
    assert_eq!(locked[0].table, "journal_entries");
    assert_eq!(locked[0].column, "status");
    assert_eq!(locked[0].locked, ["POSTED", "REVERSED"]);
}
