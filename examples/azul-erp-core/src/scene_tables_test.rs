use super::*;

use crate::mem_db::MemDb;
use crate::registry::Registry;

fn db() -> MemDb {
    MemDb::new(Registry::empty()).expect("the shell is made")
}

#[test]
fn loading_says_it_is_not_built_yet() {
    let error = load_tables(&db(), &TableMap::new()).err().expect("not built");
    assert_eq!(error, SceneError::NotBuilt(ErpError::not_built("load_tables", "L1")));
}

#[test]
fn dumping_says_it_is_not_built_yet() {
    let error = dump_tables(&db()).err().expect("not built");
    assert_eq!(error, SceneError::NotBuilt(ErpError::not_built("dump_tables", "L1")));
}

#[test]
fn the_tables_function_takes_any_database() {
    let boxed: Box<dyn ErpDb> = Box::new(db());
    assert!(load_tables(boxed.as_ref(), &TableMap::new()).is_err());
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
