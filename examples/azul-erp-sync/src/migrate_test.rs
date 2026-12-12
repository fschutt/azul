use super::*;

use azul_erp_core::mem_db::MemDb;
use azul_erp_core::registry::Registry;

#[test]
fn migrating_says_it_is_not_built_yet() {
    let db = MemDb::new(Registry::empty()).unwrap_or_else(|error| panic!("{error}"));
    let files = vec![("logo.png".to_string(), vec![1_u8, 2, 3])];
    assert_eq!(
        migrate_assets(&db, &files),
        Err(MigrateError::NotBuilt(ErpError::not_built("migrate_assets", "L4")))
    );
    assert_eq!(migrate_assets(&db, &[]), Err(MigrateError::NotBuilt(ErpError::not_built("migrate_assets", "L4"))));
}

#[test]
fn an_error_says_what_is_wrong_in_a_sentence() {
    let format = MigrateError::Format { file: "a.json".to_string(), why: "it is not JSON".to_string() };
    assert_eq!(format.to_string(), "the file a.json cannot be migrated: it is not JSON");
    let not_built: MigrateError = ErpError::not_built("migrate_assets", "L4").into();
    assert!(not_built.to_string().contains("lane L4"));
    let db: MigrateError = DbError::Busy.into();
    assert_eq!(db, MigrateError::Db(DbError::Busy));
    let boxed: Box<dyn std::error::Error> = Box::new(db);
    assert!(boxed.to_string().contains("in use"));
}

#[test]
fn an_empty_report_is_the_default() {
    assert_eq!(MigrationReport::default(), MigrationReport { migrated: 0, skipped: Vec::new() });
}
