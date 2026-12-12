use super::*;

use crate::registry::{ColType, ColumnDef, SyncClass, TableDef};

fn registry() -> Registry {
    let table = TableDef {
        name: "accounts".to_string(),
        module: "accounting".to_string(),
        columns: vec![ColumnDef {
            name: "id".to_string(),
            ty: ColType::Text,
            not_null: true,
            unique: true,
            default: None,
            fk: None,
            desc: None,
        }],
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    };
    Registry::from_parts(vec![table], Vec::new())
}

fn not_built(what: &'static str) -> DbError {
    DbError::NotBuilt(ErpError::not_built(what, "L1"))
}

#[test]
fn a_memory_database_is_made_and_holds_its_registry() {
    let db = MemDb::new(registry()).expect("the shell is made");
    assert!(db.registry().table("accounts").is_some());
    assert_eq!(db.registry().tables().count(), 1);
}

#[test]
fn it_can_stand_where_a_database_is_asked_for() {
    let db: Box<dyn ErpDb> = Box::new(MemDb::new(Registry::empty()).expect("made"));
    assert!(db.registry().table("accounts").is_none());
}

#[test]
fn every_call_that_needs_data_says_it_is_not_built_yet() {
    let db = MemDb::new(Registry::empty()).expect("made");
    assert_eq!(db.run("get_account", &[]).err(), Some(not_built("MemDb::run")));
    assert_eq!(db.transaction(&mut |_tx: &mut dyn Tx| Ok(())).err(), Some(not_built("MemDb::transaction")));
    assert_eq!(db.row_image("accounts", &[Val::from("a-1")]).err(), Some(not_built("MemDb::row_image")));
    assert_eq!(db.integrity_check().err(), Some(not_built("MemDb::integrity_check")));
}
