use super::*;

use crate::registry::{ColType, ColumnDef, SyncClass, TableDef};

fn column(name: &str, ty: ColType, not_null: bool) -> ColumnDef {
    ColumnDef { name: name.to_string(), ty, not_null, unique: false, default: None, fk: None, desc: None }
}

fn registry() -> Registry {
    let table = TableDef {
        name: "accounts".to_string(),
        module: "accounting".to_string(),
        columns: vec![column("id", ColType::Text, true), column("name", ColType::Text, true), column("balance", ColType::Money, false)],
        pk: vec!["id".to_string()],
        indices: Vec::new(),
        sync: SyncClass::Rows,
        audited: false,
    };
    Registry::from_parts(vec![table], Vec::new())
}

fn insert(db: &MemDb, id: &str, name: &str) {
    db.run("accounts__insert", &[("id", Val::from(id)), ("name", Val::from(name))]).expect("inserts");
}

#[test]
fn a_memory_database_is_made_and_holds_its_registry() {
    let db = MemDb::new(registry()).expect("made");
    assert!(db.registry().table("accounts").is_some());
    assert_eq!(db.registry().tables().count(), 1);
}

#[test]
fn it_can_stand_where_a_database_is_asked_for() {
    let db: Box<dyn ErpDb> = Box::new(MemDb::new(Registry::empty()).expect("made"));
    assert!(db.registry().table("accounts").is_none());
}

#[test]
fn a_row_goes_in_and_comes_out() {
    let db = MemDb::new(registry()).expect("made");
    insert(&db, "a-1", "Cash");
    let rows = db.run("accounts__get", &[("id", Val::from("a-1"))]).expect("reads");
    assert_eq!(rows.columns, ["id", "name", "balance"]);
    assert_eq!(rows.get(0, "name"), Some(&Val::from("Cash")));
    assert_eq!(rows.get(0, "balance"), Some(&Val::Null));
}

#[test]
fn two_memory_databases_do_not_see_each_other() {
    let a = MemDb::new(registry()).expect("made");
    let b = MemDb::new(registry()).expect("made");
    insert(&a, "a-1", "Cash");
    assert_eq!(b.run("accounts__all", &[]).expect("reads").rows.len(), 0);
    assert_eq!(a.run("accounts__all", &[]).expect("reads").rows.len(), 1);
}

#[test]
fn an_unknown_statement_is_named() {
    let db = MemDb::new(registry()).expect("made");
    assert_eq!(db.run("no_such", &[]).err(), Some(DbError::UnknownStatement("no_such".to_string())));
}

#[test]
fn a_transaction_commits_together_or_not_at_all() {
    let db = MemDb::new(registry()).expect("made");
    let touched = db
        .transaction(&mut |tx: &mut dyn Tx| {
            tx.run("accounts__insert", &[("id", Val::from("a-1")), ("name", Val::from("Cash"))])?;
            tx.run("accounts__insert", &[("id", Val::from("a-2")), ("name", Val::from("Bank"))])?;
            Ok(())
        })
        .expect("commits");
    assert_eq!(touched.0, vec![("accounts".to_string(), vec![Val::from("a-1")]), ("accounts".to_string(), vec![Val::from("a-2")])]);
    let failed = db.transaction(&mut |tx: &mut dyn Tx| {
        tx.run("accounts__insert", &[("id", Val::from("a-3")), ("name", Val::from("Safe"))])?;
        tx.run("accounts__insert", &[("id", Val::from("a-1")), ("name", Val::from("Again"))])?;
        Ok(())
    });
    assert!(matches!(failed, Err(DbError::Constraint(_))), "{failed:?}");
    assert_eq!(db.run("accounts__all", &[]).expect("reads").rows.len(), 2, "the first insert of the failed transaction is gone");
}

#[test]
fn the_row_image_is_the_row_in_column_order() {
    let db = MemDb::new(registry()).expect("made");
    insert(&db, "a-1", "Cash");
    let image = db.row_image("accounts", &[Val::from("a-1")]).expect("reads").expect("there");
    assert_eq!(image.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["id", "name", "balance"]);
    assert_eq!(db.row_image("accounts", &[Val::from("zz")]).expect("reads"), None);
    assert!(db.row_image("nope", &[Val::from("a-1")]).is_err());
    assert!(db.row_image("accounts", &[]).is_err());
}

#[test]
fn the_integrity_check_passes_on_a_healthy_database() {
    let db = MemDb::new(registry()).expect("made");
    insert(&db, "a-1", "Cash");
    db.integrity_check().expect("healthy");
}
